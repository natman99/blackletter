//! Entry identity and display text. Entries BORROW the typed corpus /
//! library rows — the wiki never flattens them into a lossy doc, so
//! every detail view gets full typed fields while search stays uniform.

use crate::database::{
    background::Background,
    class::DatabaseClass,
    condition::Condition,
    feat::DatabaseFeat,
    feature::DatabaseFeature,
    item::Equipment,
    magic_item::MagicItem,
    race::{DatabaseSubrace, Race},
    rule_section::RuleSection,
    skill::Skill,
    spell::DatabaseSpell,
    subclass::DatabaseSubclass,
    traits::Trait as DatabaseTrait,
};

/// Every browsable entity kind.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WikiKind {
    Spell,
    Feat,
    Feature,
    Item,
    MagicItem,
    Race,
    Subrace,
    Class,
    Subclass,
    Background,
    Trait,
    Condition,
    Skill,
    RuleSection,
    // Campaign-note kinds (campaign plan B1). Campaign `#item` notes
    // reuse `Item` — the `SourceLayer::Campaign` badge carries the
    // provenance, the kind stays shared.
    Npc,
    Character,
    Location,
    Event,
    Group,
    Monster,
    Lore,
    Dungeon,
}

impl WikiKind {
    /// The wiki kind a campaign tag claims. `Item` is shared with the
    /// SRD — `SourceLayer::Campaign` carries the provenance.
    #[must_use]
    pub fn from_campaign_kind(k: crate::campaign::CampaignKind) -> Self {
        use crate::campaign::CampaignKind as C;
        match k {
            C::Npc => WikiKind::Npc,
            C::Character => WikiKind::Character,
            C::Location => WikiKind::Location,
            C::Event => WikiKind::Event,
            C::Group => WikiKind::Group,
            C::Item => WikiKind::Item,
            C::Monster => WikiKind::Monster,
            C::Lore => WikiKind::Lore,
            C::Dungeon => WikiKind::Dungeon,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            WikiKind::Spell => "spell",
            WikiKind::Feat => "feat",
            WikiKind::Feature => "feature",
            WikiKind::Item => "item",
            WikiKind::MagicItem => "magic item",
            WikiKind::Race => "race",
            WikiKind::Subrace => "subrace",
            WikiKind::Class => "class",
            WikiKind::Subclass => "subclass",
            WikiKind::Background => "background",
            WikiKind::Trait => "trait",
            WikiKind::Condition => "condition",
            WikiKind::Skill => "skill",
            WikiKind::RuleSection => "rule section",
            // Lowercase like every other label: the DSL prints
            // `kind:{label}` and must round-trip through `from_key`.
            WikiKind::Npc => "npc",
            WikiKind::Character => "character",
            WikiKind::Location => "location",
            WikiKind::Event => "event",
            WikiKind::Group => "group",
            WikiKind::Monster => "monster",
            WikiKind::Lore => "lore",
            WikiKind::Dungeon => "dungeon",
        }
    }

    /// True for the kinds only campaign notes produce (`Item` is
    /// shared, so it is NOT included — check the row's layer there).
    #[must_use]
    pub fn is_campaign(&self) -> bool {
        matches!(
            self,
            WikiKind::Npc
                | WikiKind::Character
                | WikiKind::Location
                | WikiKind::Event
                | WikiKind::Group
                | WikiKind::Monster
                | WikiKind::Lore
                | WikiKind::Dungeon
        )
    }

    #[must_use]
    pub fn from_key(s: &str) -> Option<Self> {
        let k = s.trim().to_ascii_lowercase().replace(['-', '_'], " ");
        Some(match k.as_str() {
            "spell" => WikiKind::Spell,
            "feat" => WikiKind::Feat,
            "feature" => WikiKind::Feature,
            "item" | "equipment" => WikiKind::Item,
            "magic item" | "magicitem" | "magic items" => WikiKind::MagicItem,
            "race" => WikiKind::Race,
            "subrace" => WikiKind::Subrace,
            "class" => WikiKind::Class,
            "subclass" => WikiKind::Subclass,
            "background" => WikiKind::Background,
            "trait" => WikiKind::Trait,
            "condition" => WikiKind::Condition,
            "skill" => WikiKind::Skill,
            "rule section" | "rule" | "rules" | "rulesection" => WikiKind::RuleSection,
            "npc" => WikiKind::Npc,
            "character" => WikiKind::Character,
            "location" => WikiKind::Location,
            "event" => WikiKind::Event,
            "group" => WikiKind::Group,
            "monster" => WikiKind::Monster,
            "lore" => WikiKind::Lore,
            "dungeon" => WikiKind::Dungeon,
            _ => return None,
        })
    }
}

/// Provenance layer. `Pack` = the row was added or replaced by a merged
/// content pack (system or campaign layer — `Corpus::pack_touched`);
/// library rows are `Custom`. A pack row that shadows an SRD index is
/// `Pack`: the text on screen is the pack's, not the SRD's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceLayer {
    Srd,
    Pack,
    Custom,
    /// A campaign-vault note (Shale index bridge). `WikiId.index` for
    /// these rows is the vault-relative note path.
    Campaign,
}

/// Globally-unique wiki identity: kind + SRD slug (or `custom:<name>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WikiId {
    pub kind: WikiKind,
    pub index: String,
    pub layer: SourceLayer,
}

/// A reference to another wiki entry (the link graph's edge target).
pub type WikiRef = (WikiKind, String);

/// One browsable row. Borrows the corpus where possible; library entries
/// borrow the Library (a custom spell *is* a `sheet::Spell`, no
/// conversion — same contract as the picker's `custom:` rows).
#[derive(Debug, Clone)]
pub enum WikiEntry<'a> {
    Spell(&'a DatabaseSpell),
    Feat(&'a DatabaseFeat),
    Feature(&'a DatabaseFeature),
    Item(&'a Equipment),
    MagicItem(&'a MagicItem),
    Race(&'a Race),
    Subrace(&'a DatabaseSubrace),
    Class(&'a DatabaseClass),
    Subclass(&'a DatabaseSubclass),
    Background(&'a Background),
    Trait(&'a DatabaseTrait),
    Condition(&'a Condition),
    Skill(&'a Skill),
    RuleSection(&'a RuleSection),
    CustomSpell(&'a crate::sheet::spells::Spell),
    CustomFeat(&'a crate::sheet::feat::Feat),
    CustomFeature(&'a crate::sheet::feature::Feature),
    CustomItem(&'a crate::Item),
    CustomRace(&'a crate::sheet::race::Race),
    CustomBackground(&'a crate::sheet::background::Background),
    CustomTrait(&'a crate::sheet::traits::Trait),
    /// A campaign-vault note; the `WikiKind` is one of the kinds the
    /// note's tags claim (a `#event #lore` note yields two rows).
    Campaign(&'a crate::campaign::CampaignNote, WikiKind),
}

impl<'a> WikiEntry<'a> {
    #[must_use]
    pub fn kind(&self) -> WikiKind {
        match self {
            WikiEntry::Spell(_) | WikiEntry::CustomSpell(_) => WikiKind::Spell,
            WikiEntry::Feat(_) | WikiEntry::CustomFeat(_) => WikiKind::Feat,
            WikiEntry::Feature(_) | WikiEntry::CustomFeature(_) => WikiKind::Feature,
            WikiEntry::Item(_) | WikiEntry::CustomItem(_) => WikiKind::Item,
            WikiEntry::MagicItem(_) => WikiKind::MagicItem,
            WikiEntry::Race(_) | WikiEntry::CustomRace(_) => WikiKind::Race,
            WikiEntry::Subrace(_) => WikiKind::Subrace,
            WikiEntry::Class(_) => WikiKind::Class,
            WikiEntry::Subclass(_) => WikiKind::Subclass,
            WikiEntry::Background(_) | WikiEntry::CustomBackground(_) => WikiKind::Background,
            WikiEntry::Trait(_) | WikiEntry::CustomTrait(_) => WikiKind::Trait,
            WikiEntry::Condition(_) => WikiKind::Condition,
            WikiEntry::Skill(_) => WikiKind::Skill,
            WikiEntry::RuleSection(_) => WikiKind::RuleSection,
            WikiEntry::Campaign(_, k) => *k,
        }
    }

    #[must_use]
    pub fn index(&self) -> &str {
        match self {
            WikiEntry::Spell(s) => &s.index,
            WikiEntry::Feat(f) => &f.index,
            WikiEntry::Feature(f) => &f.index,
            WikiEntry::Item(i) => &i.index,
            WikiEntry::MagicItem(m) => &m.index,
            WikiEntry::Race(r) => &r.index,
            WikiEntry::Subrace(s) => &s.index,
            WikiEntry::Class(c) => &c.index,
            WikiEntry::Subclass(s) => &s.index,
            WikiEntry::Background(b) => &b.index,
            WikiEntry::Trait(t) => &t.index,
            WikiEntry::Condition(c) => &c.index,
            WikiEntry::Skill(s) => &s.index,
            WikiEntry::RuleSection(r) => &r.index,
            // Library rows are keyed by name; the `custom:` prefix routes
            // lookups exactly like the picker's (corpus indexes never
            // contain a colon).
            WikiEntry::CustomSpell(s) => &s.name,
            WikiEntry::CustomFeat(s) => &s.name,
            WikiEntry::CustomFeature(s) => &s.name,
            WikiEntry::CustomItem(s) => &s.name,
            WikiEntry::CustomRace(s) => &s.name,
            WikiEntry::CustomBackground(s) => &s.name,
            WikiEntry::CustomTrait(s) => &s.name,
            // Campaign rows are keyed by the vault-relative note path:
            // unique inside the layer, stable across rebuilds.
            WikiEntry::Campaign(n, _) => &n.path,
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            WikiEntry::Spell(s) => &s.name,
            WikiEntry::Feat(f) => &f.name,
            WikiEntry::Feature(f) => &f.name,
            WikiEntry::Item(i) => &i.name,
            WikiEntry::MagicItem(m) => &m.name,
            WikiEntry::Race(r) => &r.name,
            WikiEntry::Subrace(s) => &s.name,
            WikiEntry::Class(c) => &c.name,
            WikiEntry::Subclass(s) => &s.name,
            WikiEntry::Background(b) => &b.name,
            WikiEntry::Trait(t) => &t.name,
            WikiEntry::Condition(c) => &c.name,
            WikiEntry::Skill(s) => &s.name,
            WikiEntry::RuleSection(r) => &r.name,
            WikiEntry::CustomSpell(s) => &s.name,
            WikiEntry::CustomFeat(s) => &s.name,
            WikiEntry::CustomFeature(s) => &s.name,
            WikiEntry::CustomItem(s) => &s.name,
            WikiEntry::CustomRace(s) => &s.name,
            WikiEntry::CustomBackground(s) => &s.name,
            WikiEntry::CustomTrait(s) => &s.name,
            WikiEntry::Campaign(n, _) => &n.title,
        }
    }

    /// One-line subtitle for dense list rows.
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            WikiEntry::Spell(s) => spell_summary(
                s.level,
                &s.school.name,
                &s.casting_time,
                &s.range,
                &s.duration,
                s.concentration,
                s.ritual,
            ),
            WikiEntry::CustomSpell(s) => spell_summary(
                s.level,
                &format!("{:?}", s.school),
                &s.cast_time,
                &s.range,
                &s.duration,
                s.concentration,
                s.ritual,
            ),
            WikiEntry::Feat(f) => {
                if f.prerequisites.is_empty() {
                    "No prerequisites".to_string()
                } else {
                    let parts: Vec<String> = f
                        .prerequisites
                        .iter()
                        .map(|p| format!("{} {}+", p.ability_score.name, p.minimum_score))
                        .collect();
                    format!("Prereq: {}", parts.join(", "))
                }
            }
            WikiEntry::CustomFeat(_) => "custom feat".to_string(),
            WikiEntry::Feature(f) => {
                let cls = f.class.as_ref().map_or("—", |c| c.name.as_str());
                match &f.subclass {
                    Some(sc) => format!("{cls} · {} · level {}", sc.name, f.level),
                    None => format!("{cls} · level {}", f.level),
                }
            }
            WikiEntry::CustomFeature(_) => "custom feature".to_string(),
            WikiEntry::Item(e) => {
                let mut bits = vec![e.equipment_category.name.clone()];
                if let Some(wc) = &e.weapon_category {
                    bits.push(wc.clone());
                }
                if let Some(wr) = &e.weapon_range {
                    bits.push(wr.clone());
                }
                if let Some(ac) = &e.armor_category {
                    bits.push(ac.clone());
                }
                if let Some(ac) = &e.armor_class {
                    bits.push(format!("AC {}", ac.base));
                }
                if let Some(c) = &e.cost {
                    bits.push(format!("{} {}", c.quantity, c.unit));
                }
                bits.join(" · ")
            }
            WikiEntry::CustomItem(_) => "custom item".to_string(),
            WikiEntry::MagicItem(m) => {
                let mut bits = vec![m.rarity.name.clone(), m.equipment_category.name.clone()];
                if attunement_required(m) {
                    bits.push("attunement".to_string());
                }
                bits.join(" · ")
            }
            WikiEntry::Race(r) => {
                let bonuses: Vec<String> = r
                    .ability_bonuses
                    .iter()
                    .map(|b| format!("+{} {}", b.bonus, b.ability_score.name))
                    .collect();
                let mut s = format!("Speed {} ft · {}", r.speed, r.size);
                if !bonuses.is_empty() {
                    s.push_str(" · ");
                    s.push_str(&bonuses.join(", "));
                }
                s
            }
            WikiEntry::CustomRace(_) => "custom race".to_string(),
            WikiEntry::Subrace(s) => format!("of {}", s.race.name),
            WikiEntry::Class(c) => {
                let mut s = format!("d{}", c.hit_die);
                if let Some(sc) = &c.spellcasting
                    && let Some(ab) = &sc.spellcasting_ability
                {
                    s.push_str(&format!(" · {} caster", ab.name));
                }
                s
            }
            WikiEntry::Subclass(s) => format!("{} · {}", s.subclass_flavor, s.class.name),
            WikiEntry::Background(b) => {
                let mut bits = Vec::new();
                if let Some(g) = &b.starting_gold {
                    bits.push(format!("{} {}", g.quantity, g.unit));
                }
                if let Some(f) = &b.feature {
                    bits.push(format!("feature: {}", f.name));
                }
                bits.join(" · ")
            }
            WikiEntry::CustomBackground(_) => "custom background".to_string(),
            WikiEntry::Trait(t) => {
                let races: Vec<&str> = t.races.iter().map(|r| r.name.as_str()).collect();
                if races.is_empty() {
                    "trait".to_string()
                } else {
                    format!("races: {}", races.join(", "))
                }
            }
            WikiEntry::CustomTrait(_) => "custom trait".to_string(),
            WikiEntry::Condition(_) => "condition".to_string(),
            WikiEntry::Skill(s) => format!("{} check", s.ability_score.name),
            WikiEntry::RuleSection(_) => "rules".to_string(),
            WikiEntry::Campaign(n, _) => {
                if n.tags.is_empty() {
                    "campaign note".to_string()
                } else {
                    n.tags
                        .iter()
                        .map(|t| format!("#{t}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                }
            }
        }
    }

    /// Full detail paragraphs for the wiki's detail pane.
    #[must_use]
    pub fn detail(&self) -> Vec<String> {
        match self {
            WikiEntry::Spell(s) => {
                let mut out = vec![format!(
                    "Casting: {} · Range: {} · Components: {}{} · Duration: {}",
                    s.casting_time,
                    s.range,
                    s.components.join(", "),
                    s.material
                        .as_ref()
                        .map_or_else(String::new, |m| format!(" (material: {m})")),
                    s.duration
                )];
                out.extend(s.desc.clone());
                for hl in &s.higher_level {
                    out.push(format!("At Higher Levels: {hl}"));
                }
                out
            }
            WikiEntry::CustomSpell(s) => {
                let mut out = vec![format!(
                    "Casting: {} · Range: {} · Duration: {}",
                    s.cast_time, s.range, s.duration
                )];
                if !s.desc.is_empty() {
                    out.push(s.desc.clone());
                }
                out
            }
            WikiEntry::Feat(f) => f.desc.clone(),
            WikiEntry::CustomFeat(f) => vec![f.desc.clone()],
            WikiEntry::Feature(f) => f.desc.clone(),
            WikiEntry::CustomFeature(f) => f.effects.iter().map(|e| e.to_string()).collect(),
            WikiEntry::Item(e) => {
                let mut out = e.desc.clone();
                out.extend(e.special.clone());
                out
            }
            WikiEntry::CustomItem(_) => Vec::new(),
            WikiEntry::MagicItem(m) => m.desc.clone(),
            WikiEntry::Race(r) => vec![
                r.size_description.clone(),
                r.language_desc.clone(),
                format!("Age: {}", r.age),
                format!("Alignment: {}", r.alignment),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect(),
            WikiEntry::CustomRace(_) => Vec::new(),
            WikiEntry::Subrace(s) => {
                if s.desc.is_empty() {
                    Vec::new()
                } else {
                    vec![s.desc.clone()]
                }
            }
            WikiEntry::Class(c) => {
                let mut out = Vec::new();
                if !c.saving_throws.is_empty() {
                    let saves: Vec<&str> =
                        c.saving_throws.iter().map(|s| s.name.as_str()).collect();
                    out.push(format!("Saving throw proficiencies: {}", saves.join(", ")));
                }
                if let Some(mc) = &c.multi_classing
                    && !mc.prerequisites.is_empty()
                {
                    let req: Vec<String> = mc
                        .prerequisites
                        .iter()
                        .map(|p| format!("{} {}+", p.ability_score.name, p.minimum_score))
                        .collect();
                    out.push(format!("Multiclass prerequisite: {}", req.join(" or ")));
                }
                out
            }
            WikiEntry::Subclass(s) => s.desc.clone(),
            WikiEntry::Background(b) => {
                let mut out = Vec::new();
                if !b.starting_proficiencies.is_empty() {
                    let profs: Vec<&str> = b
                        .starting_proficiencies
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect();
                    out.push(format!("Starting proficiencies: {}", profs.join(", ")));
                }
                if let Some(f) = &b.feature {
                    let desc = match &f.desc {
                        crate::database::generic::StringOrVec::Single(s) => s.clone(),
                        crate::database::generic::StringOrVec::Multiple(v) => v.join("\n"),
                    };
                    out.push(format!("{}: {}", f.name, desc));
                }
                out
            }
            WikiEntry::CustomBackground(_) => Vec::new(),
            WikiEntry::Trait(t) => t.desc.clone(),
            WikiEntry::CustomTrait(t) => {
                if t.desc.is_empty() {
                    Vec::new()
                } else {
                    vec![t.desc.clone()]
                }
            }
            WikiEntry::Condition(c) => c.desc.clone(),
            WikiEntry::Skill(s) => s.desc.clone(),
            WikiEntry::RuleSection(r) => r
                .desc
                .split("\n\n")
                .map(|p| p.replace("##", "").replace("**", ""))
                .filter(|p| !p.trim().is_empty())
                .collect(),
            // The note body lives behind CampaignIndex::body (file I/O,
            // vault-confined): the GUI detail pane renders it through
            // the layer, not here. The search haystack carries its head.
            WikiEntry::Campaign(..) => Vec::new(),
        }
    }
}

fn spell_summary(
    level: i64,
    school: &str,
    casting_time: &str,
    range: &str,
    duration: &str,
    concentration: bool,
    ritual: bool,
) -> String {
    let mut s = format!("Level {level} {school} · {casting_time} · {range} · {duration}");
    if concentration {
        s.push_str(" · Concentration");
    }
    if ritual {
        s.push_str(" · Ritual");
    }
    s
}

/// SRD magic-item rows carry attunement only in prose ("requires
/// attunement"); the facet precomputes the flag at index build.
#[must_use]
pub fn attunement_required(m: &MagicItem) -> bool {
    m.desc
        .iter()
        .any(|d| d.to_ascii_lowercase().contains("attunement"))
}
