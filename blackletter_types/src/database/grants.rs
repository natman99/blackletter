//! Cross-class spell-list grants: the typed rule table for features and
//! subclasses that open another class's spell list — or a fixed spell
//! table — to the character (Bard's Magical Secrets, Clockwork Soul's
//! Clockwork Magic, Divine Soul's cleric list, EK/AT's restricted wizard
//! list). Consumed by the wiki `eligible:` lens (what could this
//! character take) and by the build executor (validating expanded-table
//! replacements). Features whose grant is prose-only (Arcane Initiate's
//! two chosen spells, Pact Magic's patron list) are deliberately absent
//! — never fake a gate.

/// Display-name equality tolerant of index spelling: "clockwork-soul"
/// matches "Clockwork Soul".
#[must_use]
pub fn name_eq(a: &str, b: &str) -> bool {
    a.replace(['-', '_'], " ")
        .eq_ignore_ascii_case(&b.replace(['-', '_'], " "))
}

/// Does a subclass row's prose race gate accept this character? The
/// gate is an `A or B` list of race/subrace labels (TCE bladesinging:
/// "Elf or Half-Elf"; SCAG battlerager: "Mountain Dwarf"); parts match
/// tolerantly against every name/index the character's race carries, so
/// a subrace gate resolves against the subrace row. An empty gate
/// accepts everything.
pub fn race_gate_ok(gate: &str, names: &[&str]) -> bool {
    gate.is_empty()
        || gate
            .split(" or ")
            .any(|part| names.iter().any(|n| name_eq(part, n)))
}

pub struct SpellGrant {
    /// Feature or subclass display names that carry the grant.
    pub keys: &'static [&'static str],
    /// Specific spells learned outright (wiki row names, case-insensitive).
    pub fixed: &'static [&'static str],
    /// Spell lists opened by the grant.
    pub lists: &'static [&'static str],
    /// If set, list access covers only these schools (spells-known
    /// restriction; `None` = whole list).
    pub schools: Option<&'static [&'static str]>,
    /// Highest spell level the list access reaches (0 = uncapped). The
    /// Clockwork replacement clause swaps "a spell of the same level"
    /// as a table spell, and the table tops out at 5th — so 6th-level
    /// abjuration/transmutation is never a legal pick even at 20th.
    pub max_level: i64,
}

impl SpellGrant {
    /// Whether `key` (a feature or subclass name/index) carries this grant.
    #[must_use]
    pub fn matches_key(&self, key: &str) -> bool {
        self.keys.iter().any(|k| name_eq(k, key))
    }

    /// Whether a spell (by level, school index, and class-list indexes)
    /// falls inside the grant's list access. Fixed-table membership is
    /// name-based and checked separately by callers.
    #[must_use]
    pub fn covers_spell(&self, level: i64, school: &str, classes: &[String]) -> bool {
        (self.max_level == 0 || level <= self.max_level)
            && self
                .schools
                .is_none_or(|sch| sch.iter().any(|k| k.eq_ignore_ascii_case(school)))
            && classes
                .iter()
                .any(|cls| self.lists.iter().any(|l| l.eq_ignore_ascii_case(cls)))
    }
}

const ALL_CASTER_LISTS: &[&str] = &[
    "artificer",
    "bard",
    "cleric",
    "druid",
    "ranger",
    "sorcerer",
    "warlock",
    "wizard",
];

const EK_AT_SCHOOLS: &[&str] = &[
    "abjuration",
    "divination",
    "enchantment",
    "evocation",
    "illusion",
];

pub const SPELL_LIST_GRANTS: &[SpellGrant] = &[
    SpellGrant {
        keys: &["Magical Secrets", "Additional Magical Secrets"],
        fixed: &[],
        lists: ALL_CASTER_LISTS,
        schools: None,
        max_level: 0,
    },
    SpellGrant {
        // 2014 TCE Clockwork Soul: the fixed table is learned outright;
        // when you gain a table spell you may instead learn a sorcerer,
        // WARLOCK, or wizard spell of the same level from the
        // abjuration or transmutation school (TCE p.16 Clockwork Magic;
        // the 2024 PHB drops warlock from the clause — not modeled).
        keys: &["Clockwork Magic", "Clockwork Soul"],
        fixed: &[
            "Detect Magic",
            "Shield",
            "Aid",
            "Web",
            "Dispel Magic",
            "Haste",
            "Banishment",
            "Fire Shield",
            "Wall of Stone",
            "Wall of Force",
        ],
        lists: &["sorcerer", "warlock", "wizard"],
        schools: Some(&["abjuration", "transmutation"]),
        max_level: 5,
    },
    SpellGrant {
        // XGE Divine Soul: the whole cleric list counts as sorcerer.
        keys: &["Divine Soul"],
        fixed: &[],
        lists: &["cleric"],
        schools: None,
        max_level: 0,
    },
    SpellGrant {
        keys: &["Eldritch Knight"],
        fixed: &[],
        lists: &["wizard"],
        schools: Some(EK_AT_SCHOOLS),
        max_level: 0,
    },
    SpellGrant {
        keys: &["Arcane Trickster"],
        fixed: &[],
        lists: &["wizard"],
        schools: Some(EK_AT_SCHOOLS),
        max_level: 0,
    },
];

/// The grant carried by a feature/subclass name, if any.
#[must_use]
pub fn grant_for(key: &str) -> Option<&'static SpellGrant> {
    SPELL_LIST_GRANTS.iter().find(|g| g.matches_key(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_eq_tolerates_index_spelling() {
        assert!(name_eq("clockwork-soul", "Clockwork Soul"));
        assert!(name_eq("Clockwork_Soul", "clockwork soul"));
        assert!(!name_eq("Clockwork Magic", "Clockwork Soul"));
    }

    #[test]
    fn clockwork_grant_shape() {
        let g = grant_for("Clockwork Soul").expect("clockwork grant");
        let classes = |c: &[&str]| c.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        // Legal replacement: wizard-list abjuration through 5th.
        assert!(g.covers_spell(3, "abjuration", &classes(&["wizard"])));
        assert!(g.covers_spell(5, "transmutation", &classes(&["sorcerer", "wizard"])));
        // Out: wrong school, wrong list, above the table's top level.
        assert!(!g.covers_spell(3, "necromancy", &classes(&["wizard"])));
        assert!(!g.covers_spell(2, "abjuration", &classes(&["cleric"])));
        // 2014 TCE p.16: the clause names the SORCERER, WARLOCK, and
        // WIZARD lists — Armor of Agathys (1st abjuration, warlock
        // list) is a legal Clockwork Magic replacement.
        assert!(g.covers_spell(1, "abjuration", &classes(&["warlock"])));
        assert!(!g.covers_spell(6, "transmutation", &classes(&["wizard"])));
        assert!(grant_for("the-archfey").is_none(), "patron lists stay out");
    }
}
