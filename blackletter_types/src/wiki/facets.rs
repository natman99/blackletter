//! Facet bags: every filterable fact precomputed at index-build time,
//! so per-keystroke filtering is field access, never string parsing.
//! The bucket parsers below run ONCE per row at build; their fixtures
//! are the actual SRD strings (verified against `srd/2014/en`).

/// Any / Yes / No three-state for boolean facets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tri {
    #[default]
    Any,
    Yes,
    No,
}

impl Tri {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "any" => Tri::Any,
            "yes" | "true" | "1" => Tri::Yes,
            "no" | "false" | "0" => Tri::No,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CastingBucket {
    #[default]
    Any,
    Action,
    BonusAction,
    Reaction,
    Longer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RangeBucket {
    #[default]
    Any,
    SelfTouch,
    Short,
    Long,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DurationBucket {
    #[default]
    Any,
    Instant,
    Concentration,
    Timed,
}

/// Attack-vs-save shape for spells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AttackFilter {
    #[default]
    Any,
    /// Has an attack roll (`attack_type` present).
    Attack,
    /// Has a saving throw (`dc` present).
    Save,
    /// Neither (saves you, marks, moves).
    Neither,
}

/// SRD casting-time strings are exactly: 1 action, 1 bonus action,
/// 1 reaction, 1 minute, 10 minutes, 1 hour, 8 hours, 12 hours,
/// 24 hours (verified 2026-12-01).
#[must_use]
pub fn casting_bucket(s: &str) -> CastingBucket {
    match s.trim().to_ascii_lowercase().as_str() {
        "1 action" => CastingBucket::Action,
        "1 bonus action" => CastingBucket::BonusAction,
        "1 reaction" => CastingBucket::Reaction,
        _ => CastingBucket::Longer,
    }
}

/// SRD range strings: Self, Touch, Sight, Special, Unlimited, 1 mile,
/// 500 miles, and "<N> feet" (verified 2026-12-01). <= 60 ft is Short.
#[must_use]
pub fn range_bucket(s: &str) -> RangeBucket {
    let t = s.trim().to_ascii_lowercase();
    if t == "self" || t == "touch" {
        return RangeBucket::SelfTouch;
    }
    if let Some(feet) = parse_feet(&t) {
        return if feet <= 60.0 {
            RangeBucket::Short
        } else {
            RangeBucket::Long
        };
    }
    // Sight / Special / Unlimited / mile-scale: everything else is far.
    RangeBucket::Long
}

fn parse_feet(t: &str) -> Option<f64> {
    let n = t
        .strip_suffix(" feet")
        .or_else(|| t.strip_suffix(" foot"))?
        .trim();
    n.parse().ok()
}

/// SRD duration strings: Instantaneous, "Concentration, up to …",
/// plain times ("1 minute" … "30 days"), "Up to …", "Until dispelled",
/// Special (verified 2026-12-01).
#[must_use]
pub fn duration_bucket(s: &str, concentration: bool) -> DurationBucket {
    let t = s.trim().to_ascii_lowercase();
    if concentration || t.starts_with("concentration") {
        DurationBucket::Concentration
    } else if t == "instantaneous" {
        DurationBucket::Instant
    } else {
        // Timed, "up to", "until dispelled", and Special all run on.
        DurationBucket::Timed
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpellFacets {
    pub level: u8,
    pub school: String,
    pub classes: Vec<String>,
    pub subclasses: Vec<String>,
    pub concentration: bool,
    pub ritual: bool,
    pub casting: CastingBucket,
    /// "v" / "s" / "m", lowercase.
    pub components: Vec<String>,
    pub material: bool,
    pub damage_types: Vec<String>,
    pub saves: Vec<String>,
    pub has_attack: bool,
    pub has_save: bool,
    pub aoe: Option<String>,
    pub range: RangeBucket,
    pub duration: DurationBucket,
    pub heals: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeatFacets {
    /// (ability index, minimum score).
    pub prereqs: Vec<(String, i32)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeatureFacets {
    pub class: Option<String>,
    pub subclass: Option<String>,
    pub level: u8,
    pub parent: Option<String>,
    pub has_prereqs: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemFacets {
    pub category: String,
    pub weapon_category: Option<String>,
    pub weapon_range: Option<String>,
    pub armor_category: Option<String>,
    pub properties: Vec<String>,
    /// Exact cost in copper pieces (the SRD prices items in gp, sp,
    /// AND cp — storing the raw quantity lost the unit: a 1 cp torch
    /// and a 1 gp longsword both read as 1).
    pub cost_cp: Option<i64>,
    pub weight_lb: Option<f64>,
    pub ac: Option<i64>,
    pub damage_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MagicItemFacets {
    pub rarity: String,
    pub category: String,
    pub attunement: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RaceFacets {
    pub size: String,
    pub speed: i64,
    pub ability_bonuses: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassFacets {
    pub hit_die: i64,
    pub saves: Vec<String>,
    pub caster: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MonsterFacets {
    /// Challenge rating as the corpus float (1/8 = 0.125, etc.).
    pub cr: f64,
    /// Creature type, lowercase ("undead"); subtype kept alongside so
    /// `type:devil` finds the pit fiend too.
    pub r#type: String,
    pub subtype: String,
    pub size: String,
    /// Walking speed in feet; None when the block spells no walk.
    pub walk_speed: Option<i64>,
}

/// CR as the books print it: fractions for the low end, integers
/// above. Mirrors the stat-block line so chip labels and DSL text
/// agree.
#[must_use]
pub fn cr_label(cr: f64) -> String {
    for (v, s) in [
        (0.125, "1/8"),
        (0.25, "1/4"),
        (1.0 / 3.0, "1/3"),
        (0.5, "1/2"),
        (0.75, "3/4"),
    ] {
        if (cr - v).abs() < 0.01 {
            return s.to_string();
        }
    }
    if cr.fract() == 0.0 {
        format!("{}", cr as i64)
    } else {
        format!("{cr}")
    }
}

/// Parse a CR token: `3`, `0`, `1/2`, `1/3`, `3/4`, `1/4`, `1/8`.
#[must_use]
pub fn parse_cr(s: &str) -> Option<f64> {
    let t = s.trim();
    if let Some((a, b)) = t.split_once('/') {
        let a: f64 = a.trim().parse().ok()?;
        let b: f64 = b.trim().parse().ok()?;
        if b == 0.0 {
            return None;
        }
        return Some(a / b);
    }
    t.parse().ok()
}

/// The per-row facet bag: exactly one group is filled, matching the
/// row's kind (custom rows fill the same groups as their corpus twins).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FacetBag {
    pub spell: Option<SpellFacets>,
    pub feat: Option<FeatFacets>,
    pub feature: Option<FeatureFacets>,
    pub item: Option<ItemFacets>,
    pub magic_item: Option<MagicItemFacets>,
    pub race: Option<RaceFacets>,
    pub class: Option<ClassFacets>,
    pub monster: Option<MonsterFacets>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casting_buckets_match_the_srd_string_set() {
        assert_eq!(casting_bucket("1 action"), CastingBucket::Action);
        assert_eq!(casting_bucket("1 bonus action"), CastingBucket::BonusAction);
        assert_eq!(casting_bucket("1 reaction"), CastingBucket::Reaction);
        for s in [
            "1 minute",
            "10 minutes",
            "1 hour",
            "8 hours",
            "12 hours",
            "24 hours",
        ] {
            assert_eq!(casting_bucket(s), CastingBucket::Longer, "{s}");
        }
    }

    #[test]
    fn range_buckets_match_the_srd_string_set() {
        assert_eq!(range_bucket("Self"), RangeBucket::SelfTouch);
        assert_eq!(range_bucket("Touch"), RangeBucket::SelfTouch);
        assert_eq!(range_bucket("5 feet"), RangeBucket::Short);
        assert_eq!(range_bucket("60 feet"), RangeBucket::Short);
        assert_eq!(range_bucket("90 feet"), RangeBucket::Long);
        assert_eq!(range_bucket("1 mile"), RangeBucket::Long);
        assert_eq!(range_bucket("Sight"), RangeBucket::Long);
        assert_eq!(range_bucket("Unlimited"), RangeBucket::Long);
        assert_eq!(range_bucket("Special"), RangeBucket::Long);
    }

    #[test]
    fn duration_buckets_match_the_srd_string_set() {
        assert_eq!(
            duration_bucket("Instantaneous", false),
            DurationBucket::Instant
        );
        assert_eq!(
            duration_bucket("Concentration, up to 1 minute", true),
            DurationBucket::Concentration
        );
        assert_eq!(duration_bucket("1 minute", false), DurationBucket::Timed);
        assert_eq!(
            duration_bucket("Up to 1 hour", false),
            DurationBucket::Timed
        );
        assert_eq!(
            duration_bucket("Until dispelled", false),
            DurationBucket::Timed
        );
        assert_eq!(
            duration_bucket("Special", true),
            DurationBucket::Concentration
        );
    }

    #[test]
    fn tri_parses_yes_no_any() {
        assert_eq!(Tri::parse("no"), Some(Tri::No));
        assert_eq!(Tri::parse("YES"), Some(Tri::Yes));
        assert_eq!(Tri::parse("any"), Some(Tri::Any));
        assert_eq!(Tri::parse("maybe"), None);
    }
}
