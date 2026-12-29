//! Wiki tab (plan wiki Phase D): search field, kind rail, hit list, and
//! a detail pane with cross-links and backlinks. Filter chips (Phase E)
//! sit on the same `WikiFilter` AST; the DSL bar mirrors it. The view
//! keeps an [`OwnedIndex`] (the GPUI entity can't hold a struct borrowing
//! the `Arc<Corpus>` it owns); detail text is re-fetched typed via
//! `find_entry` when a row is selected.

use gpui::{
    self, AbsoluteLength, AnyElement, App, Context, DefiniteLength, Div, Entity, FocusHandle,
    Focusable, KeyBinding, Length, Render, ScrollStrategy, SharedString, SizeRefinement, Stateful,
    StyleRefinement, UniformListScrollHandle, WeakEntity, Window, actions, div, prelude::*, px,
    uniform_list,
};
use std::path::PathBuf;
use std::sync::Arc;

use blackletter_types::campaign::CampaignIndex;
use blackletter_types::database::corpus::Corpus;
use blackletter_types::library::Library;
use blackletter_types::overrides::{Override, Overrides, RuleField};
use blackletter_types::sheet::Score;
use blackletter_types::sheet::spells::SpellType;
use blackletter_types::wiki::entry::WikiEntry;
use blackletter_types::wiki::facets::{
    AttackFilter, CastingBucket, DurationBucket, RangeBucket, Tri, cr_label, parse_cr,
};
use blackletter_types::wiki::{
    Lens, OwnedIndex, SheetContext, SheetLens, SourceLayer, WikiFilter, WikiIndex, WikiKind,
    WikiRef, apply_owned, find_entry, parse_dsl, print_filter,
};

use crate::design;
use crate::field::{Field, FieldElement, FieldOwner, field_keys};
use crate::form::{FORM_CTX, Form, FormOutcome};
use crate::root::RootView;
use crate::theme;

pub const WIKI_CTX: &str = "Wiki";
/// Applied only while a field has focus: printable keys (j/k included)
/// reach the field, and the normal-mode chords (i, j/k, brackets) do not.
const WIKI_INSERT_CTX: &str = "WikiInsert";

actions!(
    wiki_view,
    [
        WikiUp,
        WikiDown,
        WikiAdd,
        WikiRule,
        WikiPin,
        WikiPrevKind,
        WikiNextKind,
        WikiInsert,
        /// `f`: toggle the facet drawer under the query strip.
        WikiFilters,
        /// `u`: jump to the nearest structural ancestor.
        WikiParent,
        /// `shift-h` / `shift-l`: step through the current tier's siblings.
        WikiSiblingPrev,
        WikiSiblingNext,
        /// `v`: toggle comparison mode over the pinned entries.
        WikiCompare,
        /// `d`: in compare mode, dim (or show) identical rows.
        WikiDiffOnly,
        /// `ctrl-o` / `ctrl-i`: walk the jump list (vim-style).
        WikiBack,
        WikiForward,
        /// `s`: save the current filter as a named smart query.
        WikiSaveQuery,
        /// `shift-s` on a class row: pivot the query to its spell list.
        WikiSpellList,
        /// esc in normal mode: close popover, then drawer.
        WikiEscape,
    ]
);

/// Row click inside the virtualized list. The list's render closure is
/// `'static` (no `Context<Self>` there), so rows dispatch this back.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct RowSelected {
    ix: usize,
}

/// Chip click, likewise: the chip panel is its own entity, so chips
/// dispatch back instead of holding a `Context<WikiView>` listener.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct ChipToggled {
    group: Group,
    value: SharedString,
}

/// Kind-rail click inside the (cached) rail panel.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct RailPick {
    kind: WikiKind,
}

/// Cross-link click inside the (cached) detail panel.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct OpenLink {
    kind: WikiKind,
    index: SharedString,
}

/// Click on a `[[wikilink]]` span in a campaign note's body: the wiki
/// resolves it campaign-first (campaign→campaign jump), then through
/// the SRD/library name path.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct CampaignLink {
    target: SharedString,
}

/// Breadcrumb segment click (jump to that tier's entry).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct CrumbPick {
    tier: usize,
}

/// Class-page pivot button: replace the query with a saved search
/// (Spell List / Class Features).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct PivotQuery(SharedString);

/// Class ledger subclass overlay pick (None clears it).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct OverlayPick(Option<String>);

/// Breadcrumb ▾ chevron click (open/close the sibling popover).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct CrumbChevron {
    tier: usize,
}

/// Sibling-popover row click.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct SiblingPick {
    tier: usize,
    kind: WikiKind,
    index: SharedString,
}

/// Pin-strip tab click (focus a pinned entry).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct PinFocus {
    slot: usize,
}

/// Inline filter-chip × click in the query strip.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct ChipRemove {
    group: Group,
    value: SharedString,
}

/// Rail SAVED-section row click (apply a saved smart query).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct SavedPick {
    slot: usize,
}

/// Rail section header click (collapse/expand SAVED).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = wiki_view, no_json, no_register)]
struct SavedToggle;

/// Keys the wiki answers: the shared field table plus list navigation.
/// Printable characters reach the field through the input handler, so
/// `j`/`k` stay typeable in the search box.
#[must_use]
pub fn wiki_keys() -> Vec<KeyBinding> {
    // Normal mode (WIKI_CTX): chords. Insert mode (WIKI_INSERT_CTX):
    // the shared field table. Which one is live follows focus in render.
    let mut kb = field_keys(WIKI_INSERT_CTX);
    let ctx = Some(WIKI_CTX);
    kb.push(KeyBinding::new("up", WikiUp, ctx));
    kb.push(KeyBinding::new("down", WikiDown, ctx));
    kb.push(KeyBinding::new("j", WikiDown, ctx));
    kb.push(KeyBinding::new("k", WikiUp, ctx));
    kb.push(KeyBinding::new("i", WikiInsert, ctx));
    kb.push(KeyBinding::new("p", WikiPin, ctx));
    kb.push(KeyBinding::new("f2", WikiAdd, ctx));
    kb.push(KeyBinding::new("r", WikiRule, ctx));
    kb.push(KeyBinding::new("[", WikiPrevKind, ctx));
    kb.push(KeyBinding::new("]", WikiNextKind, ctx));
    // Redesign pass: drawer, lineage navigation, compare, history.
    kb.push(KeyBinding::new("f", WikiFilters, ctx));
    kb.push(KeyBinding::new("u", WikiParent, ctx));
    kb.push(KeyBinding::new("shift-h", WikiSiblingPrev, ctx));
    kb.push(KeyBinding::new("shift-l", WikiSiblingNext, ctx));
    kb.push(KeyBinding::new("v", WikiCompare, ctx));
    kb.push(KeyBinding::new("d", WikiDiffOnly, ctx));
    kb.push(KeyBinding::new("ctrl-o", WikiBack, ctx));
    kb.push(KeyBinding::new("ctrl-i", WikiForward, ctx));
    kb.push(KeyBinding::new("s", WikiSaveQuery, ctx));
    kb.push(KeyBinding::new("shift-s", WikiSpellList, ctx));
    kb.push(KeyBinding::new("escape", WikiEscape, ctx));
    kb
}

/// Kinds get a rail slot in this order (the plan's rail; `[`/`]` cycle
/// it in Phase E — Tab is not rebindable on this gpui stack).
const RAIL: &[WikiKind] = &[
    WikiKind::Spell,
    WikiKind::Feat,
    WikiKind::Feature,
    WikiKind::Item,
    WikiKind::MagicItem,
    WikiKind::Race,
    WikiKind::Subrace,
    WikiKind::Class,
    WikiKind::Subclass,
    WikiKind::Background,
    WikiKind::Trait,
    WikiKind::Condition,
    WikiKind::Skill,
    WikiKind::RuleSection,
    // Campaign-note kinds (campaign plan C3): always present so the
    // rail is stable; the counts read 0 when no vault layer is loaded.
    WikiKind::Npc,
    WikiKind::Character,
    WikiKind::Location,
    WikiKind::Event,
    WikiKind::Group,
    WikiKind::Monster,
    WikiKind::Lore,
    WikiKind::Dungeon,
];

/// The rail's VAULT section kinds: campaign-note kinds. Monster stays
/// in CORPUS (the SRD owns that kind; campaign monsters ride the
/// `Campaign` layer badge inside the same list).
const VAULT_RAIL: &[WikiKind] = &[
    WikiKind::Npc,
    WikiKind::Character,
    WikiKind::Location,
    WikiKind::Event,
    WikiKind::Group,
    WikiKind::Lore,
    WikiKind::Dungeon,
];

/// One row of clickable filter chips. Every group maps straight onto a
/// `WikiFilter` field — chips are the primary filter surface (user
/// ruling: text filters are a convenience mirror, never the gate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Levels,
    Schools,
    Classes,
    Casting,
    Concentration,
    Ritual,
    Components,
    Damage,
    Saves,
    Attack,
    Range,
    Duration,
    Prereqs,
    Categories,
    WeaponCategories,
    WeaponRanges,
    ArmorCategories,
    Properties,
    Rarities,
    Attunement,
    Sizes,
    HitDice,
    /// Monster challenge rating (dynamic: every CR the corpus carries).
    ChallengeRating,
    /// Monster creature types (dynamic; subtype included, so `devil`
    /// finds the pit fiend).
    CreatureTypes,
    /// Sheet-aware lenses: `owned` / `eligible` against the open sheet.
    Sheet,
    /// The kind gate, as an inline strip chip (the rail owns kind
    /// selection; this only lets the strip's × clear it).
    Kinds,
}

impl Group {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Group::Levels => "level",
            Group::Schools => "school",
            Group::Classes => "class",
            Group::Casting => "casting",
            Group::Concentration => "concentration",
            Group::Ritual => "ritual",
            Group::Components => "components",
            Group::Damage => "damage",
            Group::Saves => "save",
            Group::Attack => "attack",
            Group::Range => "range",
            Group::Duration => "duration",
            Group::Prereqs => "prereq",
            Group::Categories => "category",
            Group::WeaponCategories => "weapon",
            Group::WeaponRanges => "wrange",
            Group::ArmorCategories => "armor",
            Group::Properties => "property",
            Group::Rarities => "rarity",
            Group::Attunement => "attunement",
            Group::Sizes => "size",
            Group::HitDice => "hit die",
            Group::ChallengeRating => "cr",
            Group::CreatureTypes => "type",
            Group::Sheet => "sheet",
            Group::Kinds => "kind",
        }
    }

    /// Fixed vocabularies; `Schools`/`Classes`/`Properties` are computed
    /// from the index so pack content extends them automatically.
    #[must_use]
    pub fn values(self) -> Option<Vec<String>> {
        let s = |vals: &[&str]| vals.iter().map(|v| (*v).to_string()).collect();
        Some(match self {
            Group::Levels => (0..=9u8).map(|l| l.to_string()).collect(),
            Group::Casting => s(&["action", "bonus-action", "reaction", "longer"]),
            Group::Concentration | Group::Ritual | Group::Attunement => s(&["yes", "no"]),
            Group::Components => s(&["v", "s", "m"]),
            Group::Damage => s(&[
                "acid",
                "bludgeoning",
                "cold",
                "fire",
                "force",
                "lightning",
                "necrotic",
                "piercing",
                "poison",
                "psychic",
                "radiant",
                "slashing",
                "thunder",
            ]),
            Group::Saves => s(&["str", "dex", "con", "int", "wis", "cha"]),
            Group::Attack => s(&["attack", "save", "neither"]),
            Group::Range => s(&["touch", "short", "long"]),
            Group::Duration => s(&["instant", "concentration", "timed"]),
            Group::Prereqs => s(&["str", "dex", "con", "int", "wis", "cha", "none"]),
            Group::Categories => s(&[
                "adventuring-gear",
                "armor",
                "mounts-and-vehicles",
                "tools",
                "weapon",
            ]),
            Group::WeaponCategories => s(&["simple", "martial"]),
            Group::WeaponRanges => s(&["melee", "ranged"]),
            Group::ArmorCategories => s(&["light", "medium", "heavy", "shield"]),
            Group::Rarities => s(&[
                "common",
                "uncommon",
                "rare",
                "very rare",
                "legendary",
                "artifact",
                "varies",
            ]),
            Group::Sizes => s(&["tiny", "small", "medium", "large", "huge"]),
            Group::HitDice => s(&["6", "8", "10", "12"]),
            Group::Sheet => s(&["owned", "eligible"]),
            // CR and creature-type vocabularies come from the index,
            // so pack monsters extend them automatically.
            Group::Schools
            | Group::Classes
            | Group::Properties
            | Group::ChallengeRating
            | Group::CreatureTypes
            | Group::Kinds => return None,
        })
    }
}

pub struct WikiView {
    focus_handle: FocusHandle,
    /// Vim-ish: true = the query strip takes printable keys; false =
    /// chords only.
    insert: bool,
    /// Scrolls the hit list to follow the cursor (j/k, jumps).
    list_scroll: UniformListScrollHandle,
    corpus: Arc<Corpus>,
    library: Entity<Library>,
    /// The campaign-notes layer this index was built with (campaign
    /// plan C2). Kept because the detail pane reads note bodies through
    /// it and wikilink jumps resolve through it — file I/O, vault-rooted.
    campaign: Option<Arc<CampaignIndex>>,
    /// The open campaign's folder (session.campaign), where the `r`
    /// rulings feeder writes `house-rules.json`. Never the vault.
    campaign_root: Option<PathBuf>,
    /// The `r` ruling form (campaign plan D1), reused custom-entry Form.
    ruling: Option<Entity<Form>>,
    index: std::sync::Arc<OwnedIndex>,
    filter: WikiFilter,
    /// Indexes into `index.rows()`, best-rank first.
    hits: Vec<usize>,
    /// Cursor into `hits`.
    sel: usize,
    field: Field,
    counts: Vec<(WikiKind, usize)>,
    /// Vault-section counts (campaign-layer kinds with rows).
    vault_counts: Vec<(WikiKind, usize)>,
    /// Dynamic chip vocabularies (Schools/Classes/Properties).
    dynamic_values: Vec<(Group, Vec<String>)>,
    /// Route for f2/add: the root owns the sheet entity.
    root: Option<WeakEntity<RootView>>,
    /// The facet chip panel: its own entity so search keystrokes don't
    /// rebuild ~50 chips every frame.
    chips: Option<Entity<ChipPanel>>,
    detail_panel: Option<Entity<DetailPanel>>,
    rail_panel: Option<Entity<RailPanel>>,
    rail_sig: Vec<WikiKind>,
    /// Signature of the filter's chip-relevant half; drives chip dirty.
    chip_sig: String,
    /// Theme generation the cached panels were last painted under; a
    /// bump re-syncs (and thereby cache-busts) chips, rail, and detail.
    theme_gen: u64,
    has_sheet: bool,
    sheet_char: Option<blackletter_types::sheet::Character>,
    /// Session-scoped pinned entries (max 3), shown as tabs in the pin
    /// strip and compared side by side in `v` mode.
    pinned: Vec<WikiRef>,
    /// Class ledger subclass overlay (index): swaps the generic
    /// placeholder features at 3/7/15/20 for the subclass's real ones.
    overlay: Option<String>,
    /// One-shot feedback line shown in place of the match-count line.
    status: Option<SharedString>,

    // ----- redesign state (The Typeset Ledger wiki pass) -----
    /// Facet drawer open (`f`): the chip grid docks under the query
    /// strip; collapsed, the strip alone owns the top.
    drawer: bool,
    /// Comparison mode (`v`): the detail pane swaps to a schema-aligned
    /// diff matrix across the pinned entries.
    compare: bool,
    /// `d` in compare mode: dim identical rows, gold-marker the divergent.
    diff_only: bool,
    /// Open sibling popover: the breadcrumb segment index whose ▾ menu
    /// is showing (at most one at a time).
    popover: Option<usize>,
    /// The vim-style jump list (`ctrl-o`/`ctrl-i`): chronological,
    /// separate from structural lineage. Each mark carries the
    /// subclass overlay that was showing, and a Sheet mark records
    /// the sheet tab as a w-jump's origin so back/forward hop tabs.
    /// Capped at 100; persisted to the session file.
    history: Vec<JumpMark>,
    hist_pos: usize,
    /// Saved smart queries (`~/.config/blackletter/queries.json`), the
    /// rail's SAVED section; `s` saves the current filter.
    saved: Vec<SavedQuery>,
    saved_open: bool,
    /// Rail cache invalidation for the SAVED section.
    saved_sig: Vec<SavedQuery>,
    /// Detail-panel cache invalidation for compare mode.
    compare_sig: (bool, bool, Vec<Detail>),
    /// Inline parse error from the query strip's last keystroke; the
    /// last good filter stays live while this shows.
    dsl_error: Option<String>,
}

/// One jump-list mark: a wiki entry (with the overlay that was
/// showing on it) or the sheet tab.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum JumpMark {
    Entry {
        target: WikiRef,
        overlay: Option<String>,
    },
    Sheet,
}

/// Jump-list cap (cheap either way; the session file stays small).
const JUMP_CAP: usize = 100;

/// One saved smart query: a name and the canonical DSL text it applies.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedQuery {
    pub name: String,
    pub dsl: String,
}

impl SavedQuery {
    /// Load from `path`; a missing or unparseable file yields an empty
    /// list (never a crash, never a clobber — the file stays as-is).
    fn load_at(path: &std::path::Path) -> Vec<SavedQuery> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_at(list: &[SavedQuery], path: &std::path::Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

/// Everything the detail pane renders, owned (so no borrow of the
/// corpus or `self` has to outlive the element tree).
#[derive(Clone, PartialEq)]
pub(crate) struct Detail {
    addable: bool,
    /// Tri-state badge: None = no character to check against.
    pub(crate) on_sheet: Option<bool>,
    /// Non-mutating effect preview lines ("if added: ...").
    pub(crate) delta: Vec<String>,
    /// Is the selected entry pinned? (drives the pin button's label)
    pinned: bool,
    kind_label: &'static str,
    layer: &'static str,
    name: String,
    summary: String,
    /// Spell header pills: saving-throw score ("Dex") and concentration.
    save: Option<String>,
    conc: bool,
    paragraphs: Vec<String>,
    links: Vec<(WikiKind, String, String)>,
    back: Vec<(WikiKind, String, String)>,
    progression: Vec<ProgressRow>,
    /// Pact magic (warlock): the ledger labels slot columns "Slots"
    /// and marks each row's active slot level.
    pact: bool,
    /// The open sheet's level in this class (0 = not on sheet): the
    /// ledger gold-bars that row.
    sheet_level: i32,
    /// The class's subclasses (index, name) for the overlay picker.
    subclasses: Vec<(String, String)>,
    /// Class pages: (label, DSL query, count) pivot buttons that
    /// replace the linked-from chip wall (Spell List (48) [shift-s],
    /// Class Features (19)).
    pivots: Vec<(String, String, usize)>,
    /// House rules touching this row (roadmap item 3): field, ruled
    /// value, citation - the "what did WE rule" badge in the detail
    /// header. Empty when the row follows the SRD/pack as written.
    house_rules: Vec<(String, String, String)>,
    /// Campaign-note rows: the note body as lines of spans (campaign
    /// plan C3). A span with `link` Some is a resolved `[[wikilink]]`
    /// (click dispatches `CampaignLink`); unresolved links stay plain.
    campaign_body: Vec<Vec<BodySpan>>,
    /// SRD/library rows: campaign notes that link this entry's name
    /// (`mentioned in: <note path>`, max 5; click jumps to the row).
    citations: Vec<(WikiKind, String)>,
    /// Canonical breadcrumb tiers (Class > Sorcerer > Lv 2 > Font of
    /// Magic), each with its sibling list for the ▾ popovers.
    lineage: Vec<blackletter_types::wiki::lineage::LineageSeg>,
    /// The context rail's lineage tree: the innermost tier that has
    /// siblings, as (kind, index, display name) triples resolved at
    /// build time (the panel has no index to resolve through).
    tree: Vec<(WikiKind, String, String)>,
    /// The row this Detail describes, for tree current-row marking.
    self_ref: WikiRef,
    /// Tabular stat ledger: compact key/value pairs for the 4-column
    /// mono strip (Level, Action, Range, Uses...), from the row's
    /// facet bag — never a run-on metadata sentence.
    stats: Vec<(String, String)>,
    /// Prose rendered through the markdown block tree (SRD/pack desc
    /// paragraphs and campaign-note bodies both flow through it).
    blocks: Vec<blackletter_types::wiki::markdown::Block>,
    /// The row's kind, for the context rail's lineage-tree rendering.
    kind: WikiKind,
}

/// One run of body text: plain, or a clickable wikilink (the `link`
/// is the anchor-stripped target, as `CampaignIndex::resolve` takes it).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BodySpan {
    pub(crate) text: String,
    pub(crate) link: Option<String>,
}

/// One row of a class/subclass 1-20 progression table.
#[derive(Clone, PartialEq)]
struct ProgressRow {
    level: i32,
    prof: i32,
    /// Spell slots by spell level (index 0 = 1st); 0 = none. Pact
    /// slots ride the same array (the class's `pact` flag labels the
    /// columns "Slots").
    slots: [i32; 9],
    /// Feature names gained at this level, each with its wiki target
    /// when the feature row resolves (clickable in the ledger), and a
    /// flag for features sourced from the subclass overlay (tinted).
    features: Vec<(String, Option<(WikiKind, String)>, bool)>,
}

/// Wiki kinds the sheet's picker path can import onto a character.
fn map_pick_kind(kind: WikiKind) -> Option<crate::picker::PickKind> {
    Some(match kind {
        WikiKind::Spell => crate::picker::PickKind::Spell,
        WikiKind::Item => crate::picker::PickKind::Item,
        WikiKind::Feat => crate::picker::PickKind::Feat,
        WikiKind::Feature => crate::picker::PickKind::Feature,
        WikiKind::Trait => crate::picker::PickKind::Trait,
        _ => return None,
    })
}

mod detail;
mod detail_render;
mod facets;
use detail::DetailPanel;
use helpers::*;
use panels::{ChipPanel, RailPanel};
mod helpers;
mod jump;
mod nav;
mod panels;
mod queries;
mod render;
mod rulings;
#[cfg(test)]
mod tests;

impl WikiView {
    /// Follow the library entity: rebuild the wiki index whenever it
    /// changes (agent scrape via MCP, watcher reload in the GUI). The
    /// wiki is a view over the library — a stale index would hide the
    /// new row from every panel.
    pub fn follow_library(&mut self, cx: &mut Context<Self>) {
        let lib = self.library.clone();
        cx.observe(&lib, |me, _, cx| me.reload_library(cx)).detach();
    }

    fn reload_library(&mut self, cx: &mut Context<Self>) {
        self.index = std::sync::Arc::new(
            WikiIndex::build(
                &self.corpus,
                self.library.read(cx),
                self.campaign.as_deref(),
            )
            .into_owned(),
        );
        self.counts = RAIL
            .iter()
            .filter(|k| !VAULT_RAIL.contains(k))
            .map(|k| {
                (
                    *k,
                    self.index.rows().iter().filter(|r| r.id.kind == *k).count(),
                )
            })
            .collect();
        self.vault_counts = VAULT_RAIL
            .iter()
            .map(|k| {
                (
                    *k,
                    self.index
                        .rows()
                        .iter()
                        .filter(|r| r.id.kind == *k && r.id.layer == SourceLayer::Campaign)
                        .count(),
                )
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        self.refilter(cx);
        // The rail entity caches its count labels; push the new ones
        // even though the kind gate did not move.
        self.sync_rail(cx);
        cx.notify();
    }

    pub fn new(
        corpus: Arc<Corpus>,
        library: Entity<Library>,
        root: Option<WeakEntity<RootView>>,
        campaign: Option<Arc<CampaignIndex>>,
        campaign_root: Option<PathBuf>,
        cx: &mut App,
    ) -> Self {
        let index = {
            let lib = library.read(cx);
            std::sync::Arc::new(WikiIndex::build(&corpus, lib, campaign.as_deref()).into_owned())
        };
        let mut counts = Vec::new();
        for k in RAIL {
            if VAULT_RAIL.contains(k) {
                continue;
            }
            let n = index.rows().iter().filter(|r| r.id.kind == *k).count();
            counts.push((*k, n));
        }
        let vault_counts: Vec<(WikiKind, usize)> = VAULT_RAIL
            .iter()
            .map(|k| {
                (
                    *k,
                    index
                        .rows()
                        .iter()
                        .filter(|r| r.id.kind == *k && r.id.layer == SourceLayer::Campaign)
                        .count(),
                )
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        let mut me = Self {
            focus_handle: cx.focus_handle(),
            insert: false,
            list_scroll: UniformListScrollHandle::new(),
            corpus,
            library,
            campaign,
            campaign_root,
            ruling: None,
            index,
            filter: WikiFilter::default(),
            hits: Vec::new(),
            sel: 0,
            field: Field::new(""),
            counts,
            vault_counts,
            dynamic_values: Vec::new(),
            chips: None,
            detail_panel: None,
            rail_panel: None,
            rail_sig: Vec::new(),
            chip_sig: String::new(),
            theme_gen: 0,
            has_sheet: false,
            sheet_char: None,
            pinned: Vec::new(),
            overlay: None,
            root,
            status: None,
            drawer: false,
            compare: false,
            diff_only: false,
            popover: None,
            history: Vec::new(),
            hist_pos: 0,
            saved: crate::session::wiki_queries_path()
                .map(|p| SavedQuery::load_at(&p))
                .unwrap_or_default(),
            saved_open: false,
            saved_sig: Vec::new(), // first render pushes the loaded list into the rail
            compare_sig: (false, false, Vec::new()),
            dsl_error: None,
        };
        // Dynamic vocabularies from the index (pack content extends them).
        let sorted = |mut collect: Vec<String>| {
            collect.sort();
            collect.dedup();
            collect
        };
        let mut schools = Vec::new();
        let mut classes = Vec::new();
        let mut properties = Vec::new();
        let mut crs: Vec<f64> = Vec::new();
        let mut types = Vec::new();
        for r in me.index.rows() {
            if let Some(sp) = &r.facets.spell {
                schools.push(sp.school.clone());
                classes.extend(sp.classes.iter().cloned());
            }
            if let Some(ft) = &r.facets.feature
                && let Some(c) = &ft.class
            {
                classes.push(c.clone());
            }
            if let Some(it) = &r.facets.item {
                properties.extend(it.properties.iter().cloned());
            }
            if let Some(m) = &r.facets.monster {
                if m.cr > 0.0 && !crs.iter().any(|c| (c - m.cr).abs() < 0.01) {
                    crs.push(m.cr);
                }
                if !m.r#type.is_empty() {
                    types.push(m.r#type.clone());
                }
                if !m.subtype.is_empty() {
                    types.push(m.subtype.clone());
                }
            }
        }
        // CR chips sort by value, printed as the books spell them
        // (1/8, 1/4, 1/2, 1, 2, ...) — lexicographic would put 10
        // before 2.
        crs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        me.dynamic_values = vec![
            (Group::Schools, sorted(schools)),
            (Group::Classes, sorted(classes)),
            (Group::Properties, sorted(properties)),
            (
                Group::ChallengeRating,
                crs.iter().map(|c| cr_label(*c)).collect(),
            ),
            (Group::CreatureTypes, sorted(types)),
        ];
        // Land on spells: an unfiltered 1.5k-row list is noise.
        me.filter.kinds = vec![WikiKind::Spell];
        me.hits = apply_owned(&me.index, &me.filter, None);
        me
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        // A lens query borrows the open sheet's character at query time
        // (cloned once per refilter — refilters are keystroke-cheap).
        let sheet_char = self.filter.lens.and_then(|_| self.sheet_char.clone());
        if self.filter.lens.is_some() && sheet_char.is_none() {
            self.status = Some("owned:/eligible: needs an open character sheet".into());
        }
        // The hop the lens cannot make from the sheet alone: which
        // monster rows the sheet's companions stand inside.
        let ctx = sheet_char.as_ref().map(|c| SheetContext {
            c,
            lens: SheetLens {
                owned_monsters: self.corpus.owned_monsters(c),
            },
        });
        self.hits = apply_owned(&self.index, &self.filter, ctx);
        self.sel = self.sel.min(self.hits.len().saturating_sub(1));
        // The chip panel only repaints when its inputs actually change:
        // ~50 chips cost ~14ms per frame in debug, and typing must not
        // pay that.
        // has_sheet rides the signature: a sheet restored (or closed)
        // after the first sync must add/remove the lens row.
        let sig = format!(
            "{:?}",
            (
                &self.filter.kinds,
                &self.filter.facets,
                self.filter.lens,
                self.has_sheet
            )
        );
        if theme::generation() != self.theme_gen {
            self.theme_gen = theme::generation();
            self.sync_chips(cx);
            self.sync_rail(cx);
            self.sync_detail(cx);
        }
        if sig != self.chip_sig {
            self.chip_sig = sig;
            self.sync_chips(cx);
        }
        if self.rail_sig != self.filter.kinds {
            self.rail_sig = self.filter.kinds.clone();
            self.sync_rail(cx);
        }
        self.sync_detail(cx);
    }

    /// Record the open sheet's character (None = no sheet). Pushed by
    /// the root on every render: the wiki must never read root
    /// mid-update (refilter can run inside `root.update` from the
    /// w-jump and f2 paths). The equality guard keeps this from
    /// dirtying the wiki — and re-rendering root — every frame.
    pub fn note_sheet(
        &mut self,
        snap: Option<blackletter_types::sheet::Character>,
        cx: &mut Context<Self>,
    ) {
        if snap.as_ref().is_some() == self.has_sheet && snap.as_ref() == self.sheet_char.as_ref() {
            return;
        }
        self.has_sheet = snap.is_some();
        self.sheet_char = snap;
        self.refilter(cx);
    }

    /// Push the kind-gate state into the rail entity.
    fn sync_rail(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.rail_panel.clone() else {
            return;
        };
        let vault_label = self
            .campaign_root
            .as_ref()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        panel.update(cx, |p, cx| {
            p.selected = self.filter.kinds.clone();
            // Counts ride the same push: a library reload changes them
            // without moving the kind gate (2026-12-04 watcher).
            p.counts = self.counts.clone();
            p.vault = self.vault_counts.clone();
            p.saved = self.saved.clone();
            p.saved_open = self.saved_open;
            p.vault_label = vault_label.into();
            cx.notify();
        });
    }

    /// Recompute the selected entry's detail and push it into the panel.
    /// Called wherever the selection, hit list, pins, or sheet state move.
    fn sync_detail(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.detail_panel.clone() else {
            return;
        };
        let d = self.selected_detail(cx);
        panel.update(cx, |p, cx| {
            // A new selection re-arms the lineage tree's scroll-to-
            // current; the same detail re-pushed must not.
            if p.detail != d {
                p.tree_armed = None;
            }
            p.detail = d;
            p.overlay = self.overlay.clone();
            cx.notify();
        });
    }

    /// Push the chip-relevant filter state into the chip entity.
    fn sync_chips(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.chips.clone() else {
            return;
        };
        let mut rows: Vec<(Group, Vec<SharedString>)> = Vec::new();
        let mut active: Vec<(Group, SharedString)> = Vec::new();
        for g in self.visible_groups(self.has_sheet) {
            // The sheet lens lives in the query strip's pills; the
            // drawer does not repeat it (saves a row, one control per
            // filter).
            if g == Group::Sheet {
                continue;
            }
            let vals: Vec<SharedString> = self.values_for(g).into_iter().map(Into::into).collect();
            for v in &vals {
                if self.active(g, v) {
                    active.push((g, v.clone()));
                }
            }
            rows.push((g, vals));
        }
        panel.update(cx, |p, cx| {
            p.rows = rows;
            p.active = active;
            cx.notify();
        });
    }

    /// `i`: focus the bar used last (the search bar to start).
    fn on_wiki_insert(&mut self, _: &WikiInsert, window: &mut Window, cx: &mut Context<Self>) {
        self.insert = true;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// `p`: toggle a pin on the selected entry.
    fn on_wiki_pin(&mut self, _: &WikiPin, _window: &mut Window, cx: &mut Context<Self>) {
        self.pin_selected(cx);
    }

    /// Compare mode is open (drives the tray's `d diff` entry).
    #[must_use]
    pub fn compare_mode(&self) -> bool {
        self.compare
    }

    /// The entry the cursor sits on: kind + index. Public so callers
    /// (and tests across modules) can see where a jump landed.
    #[must_use]
    #[cfg(test)] // the `w` jump test asserts where the cursor landed
    pub fn selected_entry(&self) -> Option<(blackletter_types::wiki::WikiKind, String)> {
        let &h = self.hits.get(self.sel)?;
        let row = self.index.row(h);
        Some((row.id.kind, row.id.index.clone()))
    }

    /// Bring the cursor's row into view after it moves.
    fn reveal(&self) {
        self.list_scroll
            .scroll_to_item(self.sel, ScrollStrategy::Nearest);
    }

    /// esc from either field: back to normal mode (text preserved).
    fn leave_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.insert = false;
        let fh = self.focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    /// `[`/`]`: cycle the kind gate along the rail. An open gate closes
    /// on spells; a gated kind walks the rail (wrapping).
    fn cycle_kind(&mut self, delta: isize, cx: &mut Context<Self>) {
        let pos = match self.filter.kinds.as_slice() {
            [k] => RAIL.iter().position(|r| r == k).unwrap_or(0) as isize + delta,
            _ => 0,
        };
        let n = RAIL.len() as isize;
        let kind = RAIL[((pos % n + n) % n) as usize];
        self.filter.kinds = vec![kind];
        self.sel = 0;
        self.refilter(cx);
        self.sync_bar(cx);
        cx.notify();
    }
}
/// `$after` hook for `field_key_actions!`: every text change parses the
/// strip as DSL (bare words stay free-text terms, so the old search
/// recipe survives inside the new grammar). A parse error keeps the
/// last good filter and shows the message inline — the text path can
/// never wedge the view.
pub fn after_wiki_change(v: &mut WikiView, cx: &mut Context<WikiView>) {
    let text = v.field.text().to_string();
    match parse_dsl(&text) {
        Ok(f) => {
            v.dsl_error = None;
            v.filter = f;
            v.sel = 0;
            v.refilter(cx);
        }
        Err(e) => {
            v.dsl_error = Some(e.to_string());
            cx.notify();
        }
    }
}

impl FieldOwner for WikiView {
    fn field(&self) -> &Field {
        &self.field
    }

    fn field_active(&self, _cx: &App) -> bool {
        self.insert
    }

    fn field_mut(&mut self) -> &mut Field {
        &mut self.field
    }

    fn family(&self) -> SharedString {
        crate::design::MONO.into()
    }

    fn size(&self) -> f32 {
        12.0
    }

    fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for WikiView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, used) = self.field.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.caret_selection())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.insert {
            // Normal mode: printable keys are swallowed; `i` opens up.
            return;
        }
        self.field.replace_utf16(range_utf16, new_text);
        after_wiki_change(self, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }
}

impl Focusable for WikiView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
