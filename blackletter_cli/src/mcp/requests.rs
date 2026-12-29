//! The tool argument structs (root: `mcp.rs`).

use super::*;

pub(super) const DEFAULT_LIMIT: usize = 50;
pub(super) const MAX_LIMIT: usize = 200;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WikiQueryRequest {
    #[schemars(
        description = "filter DSL: bare words are substring matches; key: filters are kind:spell|feat|feature|item|magic item|race|subrace|class|subclass|background|trait|condition, level:1 or level:<=3, class:wizard, school:evocation, conc:yes, ritual:yes, cast:action|bonus-action|reaction|longer, comp:v|s|m, dmg:fire, dc:con, attack:attack|save|neither, range:self|touch|short|long, duration:instant|concentration|timed, prereq:str13 or prereq:none, category:, weapon:, wrange:, armor:, property:, cost:<=500, weight:<=50, ac:>=15, rarity:rare, attunement:yes, size:medium, speed:>=30, die:8, cr:1..3 or cr:1/2 or cr:<=1/4, type:undead"
    )]
    pub query: String,
    #[serde(default)]
    #[schemars(description = "max rows to return (default 50, cap 200)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WikiShowRequest {
    #[schemars(description = "entry kind, e.g. spell, feat, feature, item, magic item, class...")]
    pub kind: String,
    #[schemars(description = "the canonical index/slug from a wiki_query row, e.g. 'fire-bolt'")]
    pub index: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TermRequest {
    #[schemars(description = "substring to search for in names and indexes")]
    pub term: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SpellsRequest {
    #[schemars(description = "class index, e.g. wizard, cleric, ranger")]
    pub class: String,
    #[serde(default)]
    #[schemars(description = "highest spell level to list (0-9; default 9)")]
    pub level: Option<i64>,
    #[serde(default)]
    #[schemars(description = "drop spells matching these substrings (already-picked dedupe)")]
    pub exclude: Vec<String>,
    #[serde(default)]
    #[schemars(description = "subclass index: fold its expanded table into the list (flagged *)")]
    pub subclass: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClassRequest {
    #[schemars(description = "class index, e.g. wizard, fighter")]
    pub class: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SpellRequest {
    #[schemars(description = "spell name or index, e.g. 'Fire Bolt' or 'fire-bolt'")]
    pub spell: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ConcentrationRequest {
    #[schemars(description = "the spell currently being concentrated on")]
    pub current: String,
    #[schemars(description = "the spell about to be cast")]
    pub new: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CastSequenceRequest {
    #[schemars(description = "the spells cast this turn, in cast order")]
    pub casts: Vec<String>,
    /// Minions the owner commands this turn (companion index or name).
    /// A command is an ACTION like any other, and the books disagree on
    /// which one — the definition row's `command` rule decides.
    #[serde(default)]
    #[schemars(
        description = "minions commanded this turn (companion index or name), e.g. animate-dead-zombie"
    )]
    pub commands: Vec<String>,
    /// Minions brought onto the field this turn: the summon's action
    /// cost comes from the definition row's `summon.action`.
    #[serde(default)]
    #[schemars(
        description = "minions summoned this turn (companion index or name), e.g. drake-companion"
    )]
    pub summons: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SlotTableRequest {
    #[schemars(description = "class index, e.g. wizard, paladin, warlock")]
    pub class: String,
    #[schemars(description = "class level, 1-20")]
    pub level: i64,
}

// Workshop tools (workshop plan): headless build/branch/diff math.
// Deliberately NOT connected to the live desktop app — agent and app
// meet only through sheet files, and both sides guard writes: this
// server refuses to replace an existing file unless `overwrite` is
// explicit, and the app refuses to save over a file that changed on
// disk under it. Neither can silently clobber the other.

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BuildRequest {
    #[schemars(description = "the full BuildSpec JSON (schema: `blackletter_cli schema build`)")]
    pub spec: Value,
    #[schemars(
        description = "seed for HP rolls; pass the SAME seed to keep A/B branches comparable"
    )]
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TwoSpecRequest {
    pub spec_a: Value,
    pub spec_b: Value,
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SheetRequest {
    #[schemars(
        description = "the full character-sheet JSON (schema: `blackletter_cli schema character`)"
    )]
    pub character: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TwoSheetRequest {
    pub sheet_a: Value,
    pub sheet_b: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SaveSheetRequest {
    #[schemars(description = "destination path for the sheet JSON")]
    pub path: String,
    pub character: Value,
    #[schemars(description = "must be true to replace an EXISTING file (write-conflict guard)")]
    #[serde(default)]
    pub overwrite: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CampaignQueryRequest {
    #[serde(rename = "match", default)]
    #[schemars(
        description = "case-folded substring over note title, aliases, and tags; empty lists every note"
    )]
    pub note_match: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CampaignShowRequest {
    #[schemars(
        description = "vault-relative note path from a campaign_query row, e.g. 'Endara/Wash.md'"
    )]
    pub path: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LibraryAddRequest {
    #[schemars(
        description = "entry kind: spell | item | feat | race | background | feature | trait"
    )]
    pub kind: String,
    #[schemars(
        description = "the full entry JSON for that kind (schema: `blackletter_cli schema <kind>`); its `name` keys the library"
    )]
    pub data: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LibraryUpdateRequest {
    #[schemars(
        description = "entry kind: spell | item | feat | race | background | feature | trait"
    )]
    pub kind: String,
    #[schemars(description = "the library key to replace (current name of the entry)")]
    pub name: String,
    #[schemars(
        description = "the replacement entry JSON; data.name becomes the new key (rename allowed)"
    )]
    pub data: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LibraryRemoveRequest {
    #[schemars(
        description = "entry kind: spell | item | feat | race | background | feature | trait"
    )]
    pub kind: String,
    #[schemars(description = "the library key to remove")]
    pub name: String,
}
