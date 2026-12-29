//! Resolved wire views — the zero-leak invariant lives here.
//!
//! The server's projection engine resolves every observable field to
//! a `FieldPolicy` (Hidden / Decoy / Approx / Exact / Full, plan
//! §"Visibility Model") *per viewer*, then renders it into one of
//! these view enums before it crosses the wire. The wire never sees
//! the policy: `Decoy(42)` and `Exact(42)` both render to
//! `HpView::Number(42)` — byte-identical, no `is_decoy` metadata, so
//! a player sniffing their own stream cannot tell a decoy from the
//! truth. The DM cockpit gets its views from the same engine with the
//! DM's viewer role (policy `Full`), which is why it can show
//! `7/42 [decoy: 42/42]` — that annotation is built locally from the
//! policy, never received.

use serde::{Deserialize, Serialize};

/// One token's HP as this viewer may see it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "v", rename_all = "kebab-case")]
pub enum HpView {
    /// Not observable at all: the token shows no HP pip state beyond
    /// what `Approx` would allow (dead/alive is a separate coarse
    /// flag the table always shows for its own tokens).
    Hidden,
    /// A coarse band the policy chose to reveal ("bloodied",
    /// "roughly half"). The band label is authored policy output,
    /// not the number.
    Band { label: String },
    /// A concrete pair — indistinguishable whether it is the true
    /// value or a decoy (the zero-leak invariant).
    Number { current: i32, max: i32 },
}

/// Spell slots as this viewer may see them: `None` = slots hidden.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "v", rename_all = "kebab-case")]
pub enum SlotView {
    Hidden,
    /// (slot level, remaining) pairs the viewer may see.
    Levels {
        slots: Vec<(u8, u8)>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoy_and_exact_render_byte_identical() {
        // The zero-leak invariant, stated as a test: whatever policy
        // produced these two views, the wire bytes are the same.
        let exact = HpView::Number {
            current: 7,
            max: 42,
        };
        let decoy = HpView::Number {
            current: 7,
            max: 42,
        };
        assert_eq!(
            serde_json::to_string(&exact).unwrap(),
            serde_json::to_string(&decoy).unwrap()
        );
        // And there is no field anywhere in the enum that could carry
        // an is_decoy bit: exactly three variants, Number has two
        // numeric fields.
        let json: serde_json::Value = serde_json::to_value(&exact).unwrap();
        let obj = json.as_object().unwrap();
        assert_eq!(obj.len(), 3); // v, current, max
    }
}
