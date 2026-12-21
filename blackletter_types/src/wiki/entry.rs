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
    monster::DatabaseMonster,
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

/// Who may see a corpus row (VTT plan Phase 0 "visibility corpus
/// tags"). The SRD is public by definition; packs and campaign layers
/// may mark rows DM-only so the spoiler-free Player Window can filter
/// them out before they ever reach the second display. Default-open:
/// a row is `Public` unless a pack sidecar says otherwise — the safe
/// direction for existing content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Visibility {
    #[default]
    Public,
    /// DM-cockpit only: never rendered on the Player Window, never in
    /// public search results when the filter is active.
    DmOnly,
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
    Monster(&'a DatabaseMonster),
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
            WikiEntry::Monster(_) => WikiKind::Monster,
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
            WikiEntry::Monster(m) => &m.index,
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
            WikiEntry::Monster(m) => &m.name,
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
            WikiEntry::Monster(m) => format!(
                "{} {} · AC {} · {} hp · CR {}",
                m.size,
                m.r#type,
                monster_ac(m),
                m.hit_points,
                monster_cr(m)
            ),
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
            WikiEntry::Monster(m) => monster_detail(m),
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

/// Armor class as printed at the head of a stat block: the highest
/// entry with its source in parentheses.
fn monster_ac(m: &DatabaseMonster) -> String {
    if m.armor_class.is_empty() {
        return "\u{2014}".to_string();
    }
    m.armor_class
        .iter()
        .map(|a| {
            // The book prints a Dex-based block as a bare number and
            // annotates the rest ("13 (natural armor)"); the row's own
            // `desc` is the annotation when it has one.
            let kind = a.r#type.trim().to_ascii_lowercase();
            let note = if kind == "dex" {
                ""
            } else if !a.desc.trim().is_empty() {
                a.desc.trim()
            } else {
                a.r#type.trim()
            };
            if note.is_empty() {
                a.value.to_string()
            } else {
                format!("{} ({})", a.value, note.to_lowercase())
            }
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

/// Challenge rating as the book prints it: fractions for the low end,
/// integers above.
fn monster_cr(m: &DatabaseMonster) -> String {
    let cr = m.challenge_rating;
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

fn monster_detail(m: &DatabaseMonster) -> Vec<String> {
    let mut out = Vec::new();
    let kind = if m.subtype.trim().is_empty() {
        format!("{} {}", m.size, m.r#type)
    } else {
        format!("{} {} ({})", m.size, m.r#type, m.subtype)
    };
    let alignment = if m.alignment.trim().is_empty() {
        "unaligned"
    } else {
        m.alignment.trim()
    };
    out.push(format!("{kind} · {alignment}"));

    // The SRD stores speeds as "20 ft." already; print the row's own
    // text rather than re-suffixing it. A walking-only block prints
    // the book's bare "Speed 20 ft."; extra modes name themselves.
    let modes: Vec<(&String, &str)> = m
        .speed
        .iter()
        .filter(|(_, v)| v.0.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(|(mode, v)| (mode, v.0.as_str()))
        .collect();
    let speed = match modes.as_slice() {
        [(_, value)] => value.to_string(),
        modes => modes
            .iter()
            .map(|(mode, value)| format!("{mode} {value}"))
            .collect::<Vec<_>>()
            .join(", "),
    };
    out.push(format!(
        "AC {} \u{b7} {} hp{} \u{b7} Speed {}",
        monster_ac(m),
        m.hit_points,
        if m.hit_points_roll.trim().is_empty() {
            String::new()
        } else {
            format!(" ({})", m.hit_points_roll)
        },
        if speed.is_empty() { "\u{2014}" } else { &speed }
    ));

    let score = |label: &str, s: i64| format!("{label} {} ({:+})", s, (s - 10).div_euclid(2));
    out.push(
        [
            score("STR", m.strength),
            score("DEX", m.dexterity),
            score("CON", m.constitution),
            score("INT", m.intelligence),
            score("WIS", m.wisdom),
            score("CHA", m.charisma),
        ]
        .join(" \u{b7} "),
    );

    // The 5e-database proficiency rows read "Saving Throw: Strength"
    // and "Skill: Perception"; the value is the printed bonus.
    let mut saves: Vec<String> = Vec::new();
    let mut skills: Vec<String> = Vec::new();
    let mut perception = 0i64;
    for p in &m.proficiencies {
        let label = p
            .proficiency
            .name
            .rsplit(": ")
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if p.proficiency.name.starts_with("Saving Throw") {
            saves.push(format!("{label} {:+}", p.value));
        } else if p.proficiency.name.starts_with("Skill") {
            skills.push(format!("{label} {:+}", p.value));
            if label.eq_ignore_ascii_case("perception") {
                perception = perception.max(p.value);
            }
        }
    }
    if !saves.is_empty() {
        out.push(format!("Saves {}", saves.join(", ")));
    }
    if !skills.is_empty() {
        out.push(format!("Skills {}", skills.join(", ")));
    }
    if !m.damage_vulnerabilities.is_empty() {
        out.push(format!(
            "Vulnerable {}",
            m.damage_vulnerabilities.join(", ")
        ));
    }
    if !m.damage_resistances.is_empty() {
        out.push(format!("Resistant {}", m.damage_resistances.join(", ")));
    }
    if !m.damage_immunities.is_empty() {
        out.push(format!("Immune {}", m.damage_immunities.join(", ")));
    }
    let cond: Vec<&str> = m
        .condition_immunities
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    if !cond.is_empty() {
        out.push(format!("Condition immune {}", cond.join(", ")));
    }
    let mut senses: Vec<String> = Vec::new();
    let mut printed_pp: Option<String> = None;
    for (k, v) in &m.senses {
        if k.to_ascii_lowercase().contains("passive") {
            printed_pp = Some(v.0.trim().to_string());
        } else {
            senses.push(format!("{k} {}", v.0));
        }
    }
    // The row usually prints its passive; fall back to the formula
    // (10 + WIS mod + the row's own Perception bonus) when it doesn't.
    let pp =
        printed_pp.unwrap_or_else(|| (10 + (m.wisdom - 10).div_euclid(2) + perception).to_string());
    senses.push(format!("passive Perception {pp}"));
    out.push(format!("Senses {}", senses.join(", ")));
    if !m.languages.trim().is_empty() {
        out.push(format!("Languages {}", m.languages.trim()));
    }
    out.push(format!(
        "Challenge {} ({} XP) \u{b7} PB +{}",
        monster_cr(m),
        m.xp,
        m.proficiency_bonus
    ));

    for (heading, list) in [
        ("Special abilities", &m.special_abilities),
        ("Actions", &m.actions),
        ("Reactions", &m.reactions),
        ("Legendary actions", &m.legendary_actions),
    ] {
        if list.is_empty() {
            continue;
        }
        let body = list
            .iter()
            .map(|a| {
                let desc = a.desc.replace("**", "").replace('\n', " ");
                if a.name.trim().is_empty() {
                    desc
                } else {
                    format!("{} \u{2014} {}", a.name, desc)
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        out.push(format!("{heading}:\n{body}"));
    }
    if !m.desc.trim().is_empty() {
        out.push(m.desc.trim().to_string());
    }
    out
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
