use std::fmt::Display;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// The rules edition a corpus entry belongs to. The table's rulings are
/// 2014; 2024 data must never leak in untagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Edition {
    /// D&D 2014 (PHB-era SRD). The default.
    #[default]
    Y2014,
    /// D&D 2024 — only ever present if explicitly loaded.
    Y2024,
}

impl Display for Edition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Edition::Y2014 => write!(f, "2014"),
            Edition::Y2024 => write!(f, "2024"),
        }
    }
}

/// The `{ index, name, url }` reference shape shared by every SRD file.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub index: String,
    pub name: String,
    #[serde(default)]
    pub url: String,
}

#[cfg(feature = "serde")]
impl Reference {
    pub fn new(index: &str, name: &str) -> Self {
        Self {
            index: index.to_string(),
            name: name.to_string(),
            url: String::new(),
        }
    }
}

/// `{ quantity, unit }` cost shape.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub quantity: f64,
    pub unit: String,
}

impl Cost {
    /// Exact copper-piece value (SRD 2014 exchange: 1 pp = 10 gp =
    /// 2 ep = 10 sp = 100 cp). `None` for an unknown unit — never a
    /// silent gp guess. The SRD prices equipment in gp, sp, AND cp;
    /// anything that compares costs must convert through here.
    #[must_use]
    pub fn to_cp(&self) -> Option<i64> {
        let rate = match self.unit.as_str() {
            "cp" => 1,
            "sp" => 10,
            "ep" => 50,
            "gp" => 100,
            "pp" => 1000,
            _ => return None,
        };
        // SRD quantities are whole or .5 pieces; exact in tenths.
        // A half-piece of copper (or any value not expressible in
        // whole cp) is None, not a silent truncation.
        let tenths = (self.quantity * 10.0).round();
        let cp10 = (tenths as i64) * rate;
        (cp10 % 10 == 0).then(|| cp10 / 10)
    }
}

#[cfg(all(test, feature = "serde"))]
mod cost_tests {
    use super::Cost;

    #[test]
    fn srd_units_convert_to_exact_copper() {
        assert_eq!(
            Cost {
                quantity: 1.0,
                unit: "cp".into()
            }
            .to_cp(),
            Some(1)
        );
        assert_eq!(
            Cost {
                quantity: 1.0,
                unit: "sp".into()
            }
            .to_cp(),
            Some(10)
        );
        assert_eq!(
            Cost {
                quantity: 2.0,
                unit: "ep".into()
            }
            .to_cp(),
            Some(100)
        );
        assert_eq!(
            Cost {
                quantity: 15.0,
                unit: "gp".into()
            }
            .to_cp(),
            Some(1500)
        );
        assert_eq!(
            Cost {
                quantity: 550.0,
                unit: "gp".into()
            }
            .to_cp(),
            Some(55000)
        );
        // Half pieces exist in the SRD (1/2 lb ball bearings pricing).
        assert_eq!(
            Cost {
                quantity: 0.5,
                unit: "gp".into()
            }
            .to_cp(),
            Some(50)
        );
        // Unknown units and sub-copper values are None, not guesses.
        assert_eq!(
            Cost {
                quantity: 1.0,
                unit: "bitcoin".into()
            }
            .to_cp(),
            None
        );
        assert_eq!(
            Cost {
                quantity: 0.25,
                unit: "cp".into()
            }
            .to_cp(),
            None
        );
    }
}
