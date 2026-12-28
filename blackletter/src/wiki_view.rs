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

    fn select_kind(&mut self, kind: WikiKind, cx: &mut Context<Self>) {
        // Clicking the active kind clears the gate (back to all kinds).
        if self.filter.kinds.as_slice() == [kind] {
            self.filter.kinds.clear();
        } else {
            self.filter.kinds = vec![kind];
        }
        self.sel = 0;
        self.refilter(cx);
        self.sync_bar(cx);
        cx.notify();
    }

    /// Chip vocabularies: fixed tables, or computed from the index.
    #[must_use]
    fn values_for(&self, group: Group) -> Vec<String> {
        group.values().unwrap_or_else(|| {
            self.dynamic_values
                .iter()
                .find(|(g, _)| *g == group)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        })
    }

    /// Which chip rows show for the current kind gate. With no gate the
    /// panel stays short (shared groups only) — wall-to-wall chips are
    /// noise; the rail is the kind decision, the panel is the detail.
    #[must_use]
    fn visible_groups(&self, has_sheet: bool) -> Vec<Group> {
        use Group::*;
        let kinds = &self.filter.kinds;
        if kinds.is_empty() {
            // All kinds: still no dead lens chips without a sheet.
            let mut out = vec![Levels, Classes];
            if has_sheet {
                out.push(Sheet);
            }
            return out;
        }
        let show = |ks: &[WikiKind]| kinds.iter().any(|k| ks.contains(k));
        let mut out = Vec::new();
        if show(&[WikiKind::Spell, WikiKind::Feature]) {
            out.extend([Levels, Classes]);
        }
        if show(&[WikiKind::Spell]) {
            // Compact groups first: the 13-chip Damage row goes last so
            // Saves/Attack/Range/Duration stay above the panel's scroll
            // fold (user: "can we get filters for the saving throw type").
            out.extend([
                Schools,
                Casting,
                Concentration,
                Ritual,
                Components,
                Saves,
                Attack,
                Range,
                Duration,
                Damage,
            ]);
        }
        if show(&[WikiKind::Feat]) {
            out.push(Prereqs);
        }
        if show(&[WikiKind::Item]) {
            out.extend([
                Categories,
                WeaponCategories,
                WeaponRanges,
                ArmorCategories,
                Properties,
            ]);
        }
        if show(&[WikiKind::MagicItem]) {
            out.extend([Rarities, Attunement]);
        }
        if show(&[WikiKind::Race]) {
            out.push(Sizes);
        }
        if show(&[WikiKind::Class]) {
            out.push(HitDice);
        }
        if show(&[WikiKind::Monster]) {
            out.extend([ChallengeRating, CreatureTypes, Sizes]);
        }
        // The lens chips only exist with a sheet in hand (no dead chips).
        if has_sheet {
            out.push(Sheet);
        }
        out
    }

    #[must_use]
    fn active(&self, group: Group, value: &str) -> bool {
        let q = &self.filter.facets;
        match group {
            Group::Kinds => self.filter.kinds.iter().any(|k| k.label() == value),
            Group::Levels => q.levels.iter().any(|l| l.to_string() == value),
            Group::Schools => q.schools.iter().any(|v| v == value),
            Group::Classes => q.classes.iter().any(|v| v == value),
            Group::Casting => q.casting == casting_bucket(value),
            Group::Concentration => tri_of(q.concentration) == Some(value == "yes"),
            Group::Ritual => tri_of(q.ritual) == Some(value == "yes"),
            Group::Attunement => tri_of(q.attunement) == Some(value == "yes"),
            Group::Components => q.components.iter().any(|v| v == value),
            Group::Damage => q.damage_types.iter().any(|v| v == value),
            Group::Saves => q.saves.iter().any(|v| v == value),
            Group::Attack => q.attack == attack_of(value),
            Group::Range => q.range == range_of(value),
            Group::Duration => q.duration == duration_of(value),
            Group::Prereqs => {
                if value == "none" {
                    q.prereq_none
                } else {
                    q.prereq_abilities.iter().any(|(a, _)| a == value)
                }
            }
            Group::Categories => q.categories.iter().any(|v| v == value),
            Group::WeaponCategories => q.weapon_categories.iter().any(|v| v == value),
            Group::WeaponRanges => q.weapon_ranges.iter().any(|v| v == value),
            Group::ArmorCategories => q.armor_categories.iter().any(|v| v == value),
            Group::Properties => q.properties.iter().any(|v| v == value),
            Group::Rarities => q.rarities.iter().any(|v| v == value),
            Group::Sizes => q.sizes.iter().any(|v| v == value),
            Group::HitDice => q.hit_dice.iter().any(|d| d.to_string() == value),
            Group::ChallengeRating => q.cr.is_some_and(|(lo, hi)| {
                parse_cr(value).is_some_and(|v| lo - 0.01 <= v && v <= hi + 0.01)
            }),
            Group::CreatureTypes => q.creature_types.iter().any(|v| v == value),
            Group::Sheet => matches!(
                (self.filter.lens, value),
                (Some(Lens::Owned), "owned") | (Some(Lens::Eligible), "eligible")
            ),
        }
    }

    fn toggle(&mut self, group: Group, value: &str, cx: &mut Context<Self>) {
        let q = &mut self.filter.facets;
        match group {
            Group::Levels => toggle_num(&mut q.levels, value),
            Group::Schools => toggle_str(&mut q.schools, value),
            Group::Classes => toggle_str(&mut q.classes, value),
            Group::Casting => {
                let b = casting_bucket(value);
                q.casting = if q.casting == b {
                    CastingBucket::Any
                } else {
                    b
                };
            }
            Group::Concentration => q.concentration = tri_cycle(q.concentration, value),
            Group::Ritual => q.ritual = tri_cycle(q.ritual, value),
            Group::Attunement => q.attunement = tri_cycle(q.attunement, value),
            Group::Components => toggle_str(&mut q.components, value),
            Group::Damage => toggle_str(&mut q.damage_types, value),
            Group::Saves => toggle_str(&mut q.saves, value),
            Group::Attack => {
                let a = attack_of(value);
                q.attack = if q.attack == a { AttackFilter::Any } else { a };
            }
            Group::Range => {
                let r = range_of(value);
                q.range = if q.range == r { RangeBucket::Any } else { r };
            }
            Group::Duration => {
                let d = duration_of(value);
                q.duration = if q.duration == d {
                    DurationBucket::Any
                } else {
                    d
                };
            }
            Group::Prereqs => {
                if value == "none" {
                    q.prereq_none = !q.prereq_none;
                } else if let Some(i) = q.prereq_abilities.iter().position(|(a, _)| a == value) {
                    q.prereq_abilities.remove(i);
                } else {
                    q.prereq_abilities.push((value.to_string(), 0));
                }
            }
            Group::Categories => toggle_str(&mut q.categories, value),
            Group::WeaponCategories => toggle_str(&mut q.weapon_categories, value),
            Group::WeaponRanges => toggle_str(&mut q.weapon_ranges, value),
            Group::ArmorCategories => toggle_str(&mut q.armor_categories, value),
            Group::Properties => toggle_str(&mut q.properties, value),
            Group::Rarities => toggle_str(&mut q.rarities, value),
            Group::Sizes => toggle_str(&mut q.sizes, value),
            Group::HitDice => toggle_num(&mut q.hit_dice, value),
            Group::ChallengeRating => {
                // Chips toggle exact-CR pins; a range typed in the DSL
                // bar clears when one of its endpoint chips is clicked.
                let want = parse_cr(value).unwrap_or(0.0);
                q.cr = match q.cr {
                    Some((lo, hi)) if (lo - want).abs() < 0.01 || (hi - want).abs() < 0.01 => None,
                    _ => Some((want, want)),
                };
            }
            Group::CreatureTypes => toggle_str(&mut q.creature_types, value),
            Group::Sheet => {
                // One lens at a time; clicking the active one clears.
                let want = if value == "owned" {
                    Lens::Owned
                } else {
                    Lens::Eligible
                };
                self.filter.lens = if self.filter.lens == Some(want) {
                    None
                } else {
                    Some(want)
                };
            }
            Group::Kinds => {
                // The strip's kind chip: × clears the gate (the rail
                // sets it).
                if self.filter.kinds.iter().any(|k| k.label() == value) {
                    self.filter.kinds.clear();
                }
            }
        }
        self.sel = 0;
        self.refilter(cx);
        self.sync_bar(cx);
        cx.notify();
    }

    /// Reprint the query strip from the AST (chips are the source of
    /// truth; the strip shows users the syntax their clicks produce).
    /// The unified strip IS the DSL mirror, so this writes the wiki's
    /// own field — unless the user is mid-edit in it, where reprinting
    /// would fight the caret.
    fn sync_bar(&mut self, cx: &mut Context<Self>) {
        if self.insert {
            return;
        }
        let text = print_filter(&self.filter);
        if self.field.text() != text {
            self.field = Field::new(&text);
            self.field.caret_to_end();
        }
        let _ = cx;
    }

    fn chip(group: Group, value: SharedString, active: bool, slot: usize) -> Stateful<Div> {
        let captured = value.clone();
        div()
            .id(("wiki-chip", slot))
            .cursor_pointer()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(if active {
                theme::raised()
            } else {
                theme::surface_alt()
            })
            .border_1()
            .border_color(if active {
                theme::accent()
            } else {
                theme::border()
            })
            // Hover rule (design-language.md §4): an off chip's border
            // steps border() -> border_strong().
            .when(!active, |d| {
                d.hover(|d| d.border_color(theme::border_strong()))
            })
            .text_color(if active {
                theme::accent()
            } else {
                theme::subtext()
            })
            .on_click(move |_, window, cx| {
                window.dispatch_action(
                    Box::new(ChipToggled {
                        group,
                        value: captured.clone(),
                    }),
                    cx,
                );
            })
            .child(value)
    }

    fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let len = self.hits.len() as isize;
        let cur = self.sel as isize;
        self.sel = (cur + delta).rem_euclid(len) as usize;
        self.reveal();
        self.sync_detail(cx);
        cx.notify();
    }

    /// Jump to a linked/backlinked entry: relax filters until the target
    /// is in the hit list, then park the cursor on it.
    /// Sheet -> wiki: find the row for `name` (optionally kind-gated), select
    /// it, and make the list show it. Name matching folds case and
    /// hyphens/underscores; exact name beats exact index beats substring.
    /// Insert mode flag, for the root tray/status chrome.
    pub fn insert_mode(&self) -> bool {
        self.insert
    }

    /// The rail's (kind, count) badges — read by the root's campaign-
    /// layer tests to prove the merged rows reach the rail.
    #[cfg(test)]
    /// Rail-visible counts: the CORPUS section plus the VAULT section
    /// (campaign-layer kinds). Tests assert campaign rows reach the
    /// rail; the rail renders them under `VAULT: <CAMPAIGN>`.
    pub fn rail_counts(&self) -> Vec<(WikiKind, usize)> {
        self.counts
            .iter()
            .chain(self.vault_counts.iter())
            .copied()
            .collect()
    }

    pub fn open_by_name(
        &mut self,
        kind: Option<WikiKind>,
        name: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let fold = |s: &str| s.to_lowercase().replace(['-', '_'], " ");
        let needle = fold(name.trim());
        if needle.is_empty() {
            return false;
        }
        let hit = (0..3).find_map(|pass| {
            self.index.rows().iter().position(|r| {
                kind.is_none_or(|k| r.id.kind == k)
                    && match pass {
                        0 => fold(&r.name) == needle,
                        1 => fold(&r.id.index) == needle,
                        _ => fold(&r.name).contains(&needle),
                    }
            })
        });
        let Some(ri) = hit else { return false };
        let id = self.index.row(ri).id.clone();
        self.filter.text.clear();
        self.filter.kinds = vec![id.kind];
        self.refilter(cx);
        if let Some(p) = self.hits.iter().position(|&h| self.index.row(h).id == id) {
            self.sel = p;
            self.reveal();
        }
        // The w-jump is a jump: push the mark so ctrl-o hops back to
        // the sheet (the sheet side pushed the Sheet mark first).
        let target = (id.kind, id.index.clone());
        self.push_jump_mark(&target);
        self.sync_detail(cx);
        self.sync_bar(cx);
        cx.notify();
        true
    }

    /// Push one entry mark (with the current overlay) onto the jump
    /// list, truncating the forward branch and capping at JUMP_CAP.
    fn push_jump_mark(&mut self, target: &WikiRef) {
        self.history.truncate(self.hist_pos + 1);
        let mark = JumpMark::Entry {
            target: target.clone(),
            overlay: self.overlay.clone(),
        };
        if self.history.last() != Some(&mark) {
            self.history.push(mark);
        }
        if self.history.len() > JUMP_CAP {
            let drop = self.history.len() - JUMP_CAP;
            self.history.drain(0..drop);
            self.hist_pos = self.hist_pos.saturating_sub(drop);
        }
        self.hist_pos = self.history.len().saturating_sub(1);
    }

    /// A body `[[wikilink]]` is clickable when it resolves somewhere:
    /// a campaign note (title/alias) or an index row by folded name —
    /// the same passes `open_by_name` uses. Unresolved links stay plain.
    #[must_use]
    fn wikilink_resolvable(&self, target: &str) -> bool {
        if self
            .campaign
            .as_ref()
            .is_some_and(|ci| ci.resolve(target).is_some())
        {
            return true;
        }
        let fold = |s: &str| s.to_lowercase().replace(['-', '_'], " ");
        let needle = fold(target.trim());
        !needle.is_empty()
            && self
                .index
                .rows()
                .iter()
                .any(|r| fold(&r.name) == needle || fold(&r.id.index) == needle)
    }

    /// Body-wikilink click: campaign notes jump first (campaign→campaign
    /// through `CampaignIndex::resolve`), SRD/library names take the
    /// `open_by_name` path.
    fn open_campaign_link(&mut self, target: &str, cx: &mut Context<Self>) {
        if let Some(note) = self.campaign.as_ref().and_then(|ci| ci.resolve(target))
            && let Some(row) = self
                .index
                .rows()
                .iter()
                .find(|r| r.id.layer == SourceLayer::Campaign && r.id.index == note.path)
        {
            self.jump(&(row.id.kind, note.path.clone()), cx);
            return;
        }
        self.open_by_name(None, target, cx);
    }

    /// Pin button: toggles the selected entry's pin.
    fn pin_selected(&mut self, cx: &mut Context<Self>) {
        let Some(&i) = self.hits.get(self.sel) else {
            return;
        };
        let row = self.index.row(i);
        let id = (row.id.kind, row.id.index.clone());
        match self.pinned.iter().position(|p| *p == id) {
            Some(p) => {
                self.pinned.remove(p);
            }
            None => self.pinned.push(id),
        }
        // The "compare needs two pins" nag dies the moment the second
        // pin lands — the Compare button's count badge says it live.
        if self.pinned.len() >= 2
            && self
                .status
                .as_deref()
                .is_some_and(|st| st.starts_with("compare needs"))
        {
            self.status = None;
        }
        self.sync_detail(cx);
        cx.notify();
    }

    fn unpin(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.pinned.len() {
            self.pinned.remove(i);
            self.sync_detail(cx);
            cx.notify();
        }
    }

    // ----- redesign navigation -----

    /// The selected row's index position (None when the list is empty).
    fn sel_row(&self) -> Option<usize> {
        self.hits.get(self.sel).copied()
    }

    /// The current tier's sibling list: the deepest (innermost)
    /// lineage segment that carries one — the tier the cursor's entry
    /// actually lives in (the subclass kit, not the class list).
    fn current_siblings(&self) -> Option<(usize, Vec<WikiRef>)> {
        let row = self.sel_row()?;
        let segs = &self.index.row(row).lineage;
        segs.iter()
            .enumerate()
            .rev()
            .find(|(_, s)| !s.siblings.is_empty())
            .map(|(tier, s)| {
                let sibs = s.siblings.clone();
                (tier, sibs)
            })
    }

    /// `shift-h`/`shift-l`: step to the previous/next sibling in the
    /// current tier (level order for feature kits), staying in the
    /// detail pane. Wraps.
    fn step_sibling(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some((_, sibs)) = self.current_siblings() else {
            self.status = Some("no siblings at this tier".into());
            cx.notify();
            return;
        };
        let Some(row) = self.sel_row() else { return };
        let me = (
            self.index.row(row).id.kind,
            self.index.row(row).id.index.clone(),
        );
        let cur = sibs.iter().position(|s| *s == me).unwrap_or(0);
        let next = (cur as isize + delta).rem_euclid(sibs.len() as isize) as usize;
        self.jump(&sibs[next], cx);
    }

    /// `u`: jump to the nearest structural ancestor (the innermost
    /// lineage segment that names a real row: Restore Balance ->
    /// Clockwork Soul -> Sorcerer).
    fn jump_parent(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.sel_row() else { return };
        let segs = &self.index.row(row).lineage;
        if let Some(anc) = segs.iter().rev().find_map(|s| s.entry.clone()) {
            self.jump(&anc, cx);
        } else {
            self.status = Some("top of this entry's lineage".into());
            cx.notify();
        }
    }

    /// `f`: toggle the facet drawer.
    fn on_wiki_filters(&mut self, _: &WikiFilters, _window: &mut Window, cx: &mut Context<Self>) {
        self.drawer = !self.drawer;
        self.popover = None;
        cx.notify();
    }

    /// `v`: toggle comparison mode (needs at least two pins).
    fn on_wiki_compare(&mut self, _: &WikiCompare, window: &mut Window, cx: &mut Context<Self>) {
        if !self.compare && self.pinned.len() < 2 {
            self.status = Some("compare needs two pins (p on two entries first)".into());
            cx.notify();
            return;
        }
        self.compare = !self.compare;
        self.popover = None;
        if self.compare
            && self
                .status
                .as_deref()
                .is_some_and(|st| st.starts_with("compare needs"))
        {
            self.status = None;
        }
        // The matrix lives in the cached detail panel: a notify alone
        // leaves the cached subtree painted until the next input
        // event. window.refresh() ignores caching (the theme path
        // uses the same hammer).
        window.refresh();
        cx.notify();
    }

    /// `shift-s`: on a class row, the Spell List pivot (the same
    /// query the pivot button sends); a no-op elsewhere.
    fn on_spell_list(&mut self, _: &WikiSpellList, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row_i) = self.sel_row() else {
            return;
        };
        let row = self.index.row(row_i);
        if row.id.kind != WikiKind::Class {
            return;
        }
        let q = SharedString::from(format!("kind:spell class:{}", row.id.index));
        self.on_pivot_query(&PivotQuery(q), window, cx);
    }

    /// Pivot button: rewrite the query strip and re-parse (the same
    /// path typing takes, so chips and the rail follow).
    fn on_pivot_query(&mut self, ev: &PivotQuery, _window: &mut Window, cx: &mut Context<Self>) {
        self.field.select_all();
        self.field.delete_selection();
        self.field.insert(&ev.0);
        after_wiki_change(self, cx);
        cx.notify();
    }

    /// Class ledger overlay pick: re-sync the detail so the ledger
    /// rebuilds with the subclass's real features. Picking the same
    /// subclass again clears the overlay.
    fn on_overlay_pick(&mut self, ev: &OverlayPick, _window: &mut Window, cx: &mut Context<Self>) {
        let same = ev.0.is_some() && ev.0 == self.overlay;
        self.overlay = if same { None } else { ev.0.clone() };
        // The current mark remembers the overlay: ctrl-o back to this
        // class later restores the same subclass preview.
        if let Some(JumpMark::Entry { overlay, .. }) = self.history.get_mut(self.hist_pos) {
            *overlay = self.overlay.clone();
        }
        self.sync_detail(cx);
        cx.notify();
    }

    /// `d`: in compare mode, dim identical rows.
    fn on_wiki_diff_only(&mut self, _: &WikiDiffOnly, window: &mut Window, cx: &mut Context<Self>) {
        if !self.compare {
            return;
        }
        self.diff_only = !self.diff_only;
        // Cached-panel repaint, as in on_wiki_compare.
        window.refresh();
        cx.notify();
    }

    /// `ctrl-o`/`ctrl-i`: walk the jump list, kept separate from
    /// structural lineage so a w-jump from the sheet still steps back.
    /// An Entry mark restores its overlay; a Sheet mark hops tabs.
    fn history_step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.is_empty() {
            return;
        }
        let next = self.hist_pos as isize + delta;
        if next < 0 || next as usize >= self.history.len() {
            return;
        }
        self.hist_pos = next as usize;
        match self.history[self.hist_pos].clone() {
            JumpMark::Entry { target, overlay } => {
                // Resume the exact view: the overlay that was showing.
                self.overlay = overlay;
                // jump() pushes history; suppress that for history steps.
                self.jump_inner(&target, true, cx);
            }
            JumpMark::Sheet => {
                // Hop to the sheet tab. Deferred: the wiki must not
                // update root mid-update (the w-jump path put root on
                // the stack once already). active_window() is focus-
                // based and None in headless tests, so scan the window
                // list for the RootView window — the sheet's w-jump
                // uses the same route.
                let _ = window;
                cx.defer(|cx| {
                    if let Some(win) = cx
                        .windows()
                        .into_iter()
                        .find_map(|w| w.downcast::<crate::root::RootView>())
                    {
                        let _ = win.update(cx, |root, window, cx| {
                            root.set_mode(crate::root::Mode::Sheet, window, cx);
                        });
                    }
                });
                cx.notify();
            }
        }
    }

    /// The sheet side of the w-jump: record the sheet tab as the
    /// origin mark before the entry push, so `ctrl-o` hops back.
    pub(crate) fn push_sheet_mark(&mut self) {
        self.history.truncate(self.hist_pos + 1);
        if self.history.last() != Some(&JumpMark::Sheet) {
            self.history.push(JumpMark::Sheet);
        }
        if self.history.len() > JUMP_CAP {
            let drop = self.history.len() - JUMP_CAP;
            self.history.drain(0..drop);
            self.hist_pos = self.hist_pos.saturating_sub(drop);
        }
        self.hist_pos = self.history.len().saturating_sub(1);
    }

    /// The jump list in session-file shape: (kind label, index);
    /// kind "" marks the sheet tab.
    #[must_use]
    pub(crate) fn jump_marks_for_session(&self) -> Vec<(String, String)> {
        self.history
            .iter()
            .map(|m| match m {
                JumpMark::Entry { target, .. } => (target.0.label().to_string(), target.1.clone()),
                JumpMark::Sheet => (String::new(), String::new()),
            })
            .collect()
    }

    /// Restore a persisted jump list (session load); unresolvable
    /// kinds are dropped rather than poisoning the list.
    pub(crate) fn load_jumps(&mut self, marks: &[(String, String)]) {
        self.history = marks
            .iter()
            .filter_map(|(k, idx)| {
                if k.is_empty() {
                    return Some(JumpMark::Sheet);
                }
                let kind = WikiKind::from_key(k)?;
                Some(JumpMark::Entry {
                    target: (kind, idx.clone()),
                    overlay: None,
                })
            })
            .collect();
        self.hist_pos = self.history.len().saturating_sub(1);
    }

    /// `s`: save the current filter as a named smart query. The name
    /// comes from the ruling-form pattern: a one-field Form.
    fn on_save_query(&mut self, _: &WikiSaveQuery, window: &mut Window, cx: &mut Context<Self>) {
        if self.ruling.is_some() {
            return;
        }
        let dsl = print_filter(&self.filter);
        let wiki = cx.entity().downgrade();
        let form = cx.new(|cx| {
            Form::new(
                "Save smart query".to_string(),
                &[("name", String::new())],
                move |outcome, window, cx| {
                    wiki.update(cx, |v, cx| v.on_save_form(outcome, &dsl, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.ruling = Some(form.clone());
        window.focus(&form.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn on_save_form(
        &mut self,
        outcome: FormOutcome,
        dsl: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ruling = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            FormOutcome::Cancelled => {
                self.status = Some("query not saved".into());
                cx.notify();
            }
            FormOutcome::Saved(pairs) => {
                let name = pairs
                    .iter()
                    .find(|(l, _)| l == "name")
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap_or_default();
                if name.is_empty() {
                    self.status = Some("query needs a name".into());
                    cx.notify();
                    return;
                }
                self.saved.retain(|q| q.name != name);
                self.saved.push(SavedQuery {
                    name: name.clone(),
                    dsl: dsl.to_string(),
                });
                match crate::session::wiki_queries_path() {
                    Some(p) => match SavedQuery::save_at(&self.saved, &p) {
                        Ok(()) => self.status = Some(format!("saved query: {name}").into()),
                        Err(e) => self.status = Some(format!("query not saved: {e}").into()),
                    },
                    None => self.status = Some("no config dir — query not saved".into()),
                }
                self.saved_open = true;
                self.sync_rail(cx);
                cx.notify();
            }
        }
    }

    /// Apply a saved query by index (rail SAVED section click).
    fn apply_saved(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(q) = self.saved.get(i).cloned() else {
            return;
        };
        match parse_dsl(&q.dsl) {
            Ok(f) => {
                self.filter = f;
                self.sel = 0;
                self.refilter(cx);
                self.sync_bar(cx);
                self.status = Some(format!("query: {}", q.name).into());
                cx.notify();
            }
            Err(e) => {
                self.status =
                    Some(format!("saved query {name} won't parse: {e}", name = q.name).into());
                cx.notify();
            }
        }
    }

    /// esc in normal mode: close the popover, then the drawer, then
    /// (with both closed) nothing — esc never leaves the tab.
    fn on_escape(&mut self, _: &WikiEscape, window: &mut Window, cx: &mut Context<Self>) {
        if self.ruling.is_some() {
            return; // the form owns esc while open
        }
        if self.popover.take().is_some() || self.drawer {
            self.drawer = false;
            cx.notify();
            return;
        }
        if self.compare {
            self.compare = false;
            cx.notify();
            return;
        }
        let _ = window;
    }

    /// Breadcrumb segment click: jump to that tier's entry (bucket
    /// segments are not jumpable).
    fn pick_breadcrumb(&mut self, tier: usize, cx: &mut Context<Self>) {
        let Some(row) = self.sel_row() else { return };
        let segs = &self.index.row(row).lineage;
        if let Some(Some(entry)) = segs.get(tier).map(|s| s.entry.clone()) {
            self.jump(&entry, cx);
        }
    }

    /// ▾ chevron click: open/close the sibling popover for that tier.
    fn toggle_popover(&mut self, tier: usize, cx: &mut Context<Self>) {
        self.popover = if self.popover == Some(tier) {
            None
        } else if self
            .index
            .row(self.sel_row().unwrap_or(0))
            .lineage
            .get(tier)
            .is_some_and(|s| !s.siblings.is_empty())
        {
            Some(tier)
        } else {
            None
        };
        cx.notify();
    }

    /// Popover row click: jump to that sibling and close the menu.
    fn pick_sibling(&mut self, tier: usize, sib: WikiRef, cx: &mut Context<Self>) {
        self.popover = None;
        let _ = tier;
        self.jump(&sib, cx);
    }

    /// Pin-strip tab click: focus a pinned entry without losing the
    /// list's own selection (the tab bar is the compare queue).
    fn focus_pin(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(p) = self.pinned.get(i).cloned() else {
            return;
        };
        self.jump(&p, cx);
    }

    /// The filter AST rendered as removable chips for the query strip:
    /// every active facet/kind/lens becomes `value ×`. Clicking × runs
    /// the same `toggle` the drawer chips run, so the strip and the
    /// drawer mutate one AST.
    fn strip_chips(&self) -> Vec<(Group, SharedString)> {
        let mut out: Vec<(Group, SharedString)> = Vec::new();
        for k in &self.filter.kinds {
            out.push((Group::Kinds, k.label().into()));
        }
        if let Some(lens) = self.filter.lens {
            let label = match lens {
                Lens::Owned => "owned",
                Lens::Eligible => "eligible",
            };
            out.push((Group::Sheet, label.into()));
        }
        let q = &self.filter.facets;
        for l in &q.levels {
            out.push((Group::Levels, l.to_string().into()));
        }
        for s in &q.schools {
            out.push((Group::Schools, s.clone().into()));
        }
        for c in &q.classes {
            out.push((Group::Classes, c.clone().into()));
        }
        for (g, tri) in [
            (Group::Concentration, q.concentration),
            (Group::Ritual, q.ritual),
            (Group::Attunement, q.attunement),
        ] {
            if tri != Tri::Any {
                out.push((g, if tri == Tri::Yes { "yes" } else { "no" }.into()));
            }
        }
        if q.casting != CastingBucket::Any {
            out.push((
                Group::Casting,
                format!("{:?}", q.casting).to_lowercase().into(),
            ));
        }
        for c in &q.components {
            out.push((Group::Components, c.clone().into()));
        }
        for d in &q.damage_types {
            out.push((Group::Damage, d.clone().into()));
        }
        for s in &q.saves {
            out.push((Group::Saves, s.clone().into()));
        }
        if q.attack != AttackFilter::Any {
            out.push((
                Group::Attack,
                format!("{:?}", q.attack).to_lowercase().into(),
            ));
        }
        if q.range != RangeBucket::Any {
            out.push((Group::Range, format!("{:?}", q.range).to_lowercase().into()));
        }
        if q.duration != DurationBucket::Any {
            out.push((
                Group::Duration,
                format!("{:?}", q.duration).to_lowercase().into(),
            ));
        }
        for (a, m) in &q.prereq_abilities {
            out.push((
                Group::Prereqs,
                if *m > 0 { format!("{a}{m}") } else { a.clone() }.into(),
            ));
        }
        for c in &q.categories {
            out.push((Group::Categories, c.clone().into()));
        }
        for c in &q.weapon_categories {
            out.push((Group::WeaponCategories, c.clone().into()));
        }
        for r in &q.weapon_ranges {
            out.push((Group::WeaponRanges, r.clone().into()));
        }
        for a in &q.armor_categories {
            out.push((Group::ArmorCategories, a.clone().into()));
        }
        for p in &q.properties {
            out.push((Group::Properties, p.clone().into()));
        }
        for r in &q.rarities {
            out.push((Group::Rarities, r.clone().into()));
        }
        for s in &q.sizes {
            out.push((Group::Sizes, s.clone().into()));
        }
        for t in &q.creature_types {
            out.push((Group::CreatureTypes, t.clone().into()));
        }
        out
    }

    /// Remove one inline chip (the strip's ×): runs the same toggle the
    /// drawer chip would, so both mutate the AST identically.
    fn remove_chip(&mut self, group: Group, value: &str, cx: &mut Context<Self>) {
        self.toggle(group, value, cx);
    }

    /// Count of active filters, for the collapsed drawer's badge.
    fn filter_count(&self) -> usize {
        self.strip_chips().len()
    }

    fn jump(&mut self, target: &WikiRef, cx: &mut Context<Self>) {
        self.jump_inner(target, false, cx);
    }

    fn jump_inner(&mut self, target: &WikiRef, from_history: bool, cx: &mut Context<Self>) {
        let Some(row) = self.index.find(target.0, &target.1) else {
            return;
        };
        if !self.hits.contains(&row) {
            self.filter.text.clear();
            if !self.filter.kinds.contains(&target.0) {
                self.filter.kinds.clear();
            }
            self.refilter(cx);
        }
        if let Some(pos) = self.hits.iter().position(|&i| i == row) {
            self.sel = pos;
            self.reveal();
        }
        if !from_history {
            self.push_jump_mark(target);
        }
        self.popover = None;
        self.sync_detail(cx);
        self.sync_bar(cx);
        cx.notify();
    }

    /// f2 / detail button: import the selected entry into the loaded
    /// character through the picker's engine path, echoing the sheet's
    /// own report line into the wiki status.
    pub(crate) fn add_selected(&mut self, cx: &mut Context<Self>) {
        let Some(&row_i) = self.hits.get(self.sel) else {
            return;
        };
        let row = self.index.row(row_i);
        let kind = row.id.kind;
        let Some(pick) = map_pick_kind(kind) else {
            self.status = Some(format!("{} entries don't go on a sheet", kind.label()).into());
            cx.notify();
            return;
        };
        let (index, name) = (row.id.index.clone(), row.name.clone());
        let Some(root) = self.root.clone() else {
            self.status = Some("no character loaded".into());
            cx.notify();
            return;
        };
        let line = root
            .update(cx, |root, cx| {
                root.sheet_view().cloned().map(|sheet| {
                    sheet.update(cx, |sheet, cx| sheet.add_from_wiki(pick, &index, cx))
                })
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| "no character loaded".to_string());
        self.status = Some(format!("{name}: {line}").into());
        self.sync_detail(cx);
        cx.notify();
    }

    /// `r` on a selected campaign-note row (campaign plan D1): open the
    /// ruling form. The note is the citation; the ruling lands in the
    /// open campaign's `house-rules.json` — never in the vault (Shale
    /// owns vault writes; blackletter's write-back target is the
    /// campaign folder).
    fn on_wiki_rule(&mut self, _: &WikiRule, window: &mut Window, cx: &mut Context<Self>) {
        if self.ruling.is_some() {
            return;
        }
        let Some(&row_i) = self.hits.get(self.sel) else {
            return;
        };
        let row = self.index.row(row_i);
        if row.id.layer != SourceLayer::Campaign {
            self.status = Some("r rules from a campaign note — pick a campaign row first".into());
            cx.notify();
            return;
        }
        let path = row.id.index.clone();
        let (pre_kind, pre_index) = self.solo_srd_target(&path);
        let wiki = cx.entity().downgrade();
        let form = cx.new(|cx| {
            Form::new(
                format!("Ruling from {path}"),
                &[
                    ("kind", pre_kind),
                    ("index", pre_index),
                    ("field", String::new()),
                    ("value", String::new()),
                    ("anchor", String::new()),
                ],
                move |outcome, window, cx| {
                    wiki.update(cx, |v, cx| v.on_ruling_form(outcome, &path, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.ruling = Some(form.clone());
        window.focus(&form.read(cx).focus_handle(cx), cx);
        self.status = Some("ruling: fill the rows, then ctrl-s to save".into());
        cx.notify();
    }

    /// Prefill for the ruling form: if the note's title or body links
    /// resolve to exactly ONE non-campaign wiki entry (folded exact
    /// name/index, the `open_by_name` passes minus the substring pass),
    /// that row's kind+index prefill the target. Ambiguity or nothing
    /// resolves to empty rows — the user types the target.
    fn solo_srd_target(&self, note_path: &str) -> (String, String) {
        let fold = |s: &str| s.to_lowercase().replace(['-', '_'], " ");
        let mut names: Vec<String> = Vec::new();
        if let Some(ci) = &self.campaign {
            if let Some(note) = ci.notes().iter().find(|n| n.path == note_path) {
                names.push(note.title.clone());
            }
            names.extend(
                ci.links()
                    .iter()
                    .filter(|(source, _)| source == note_path)
                    .map(|(_, target)| {
                        target
                            .split('#')
                            .next()
                            .unwrap_or(target)
                            .trim()
                            .to_string()
                    }),
            );
        }
        let mut found: Vec<(WikiKind, String)> = Vec::new();
        for name in &names {
            let needle = fold(name.trim());
            if needle.is_empty() {
                continue;
            }
            if let Some(r) = self.index.rows().iter().find(|r| {
                r.id.layer != SourceLayer::Campaign
                    && (fold(&r.name) == needle || fold(&r.id.index) == needle)
            }) {
                let id = (r.id.kind, r.id.index.clone());
                if !found.contains(&id) {
                    found.push(id);
                }
            }
        }
        if found.len() == 1 {
            (found[0].0.label().to_string(), found[0].1.clone())
        } else {
            (String::new(), String::new())
        }
    }

    /// The form's answer: dismiss, refocus the wiki, and on save fold
    /// the ruling into the campaign's house-rules file.
    fn on_ruling_form(
        &mut self,
        outcome: FormOutcome,
        note_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ruling = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            FormOutcome::Saved(pairs) => self.save_ruling(&pairs, note_path, cx),
            FormOutcome::Cancelled => {
                self.status = Some("ruling form closed — nothing saved".into());
                cx.notify();
            }
        }
    }

    /// Validate the form pairs and merge one [`Override`] into
    /// `<campaign>/house-rules.json`: an existing entry for the same
    /// (kind, index, field) is REPLACED in place (re-ruling a field is
    /// the common edit, and `Overrides::apply` is last-wins anyway);
    /// otherwise the entry is appended. The file is re-serialized
    /// pretty through `Overrides::save`, so it stays hand-editable and
    /// validator-clean. A file that won't parse is refused, never
    /// clobbered.
    fn save_ruling(&mut self, pairs: &[(String, String)], note_path: &str, cx: &mut Context<Self>) {
        let get = |label: &str| {
            pairs
                .iter()
                .find(|(l, _)| l == label)
                .map(|(_, v)| v.trim().to_owned())
                .unwrap_or_default()
        };
        let reject = |this: &mut Self, why: String, cx: &mut Context<Self>| {
            this.status = Some(format!("ruling not saved: {why}").into());
            cx.notify();
        };
        let (kind_raw, index) = (get("kind"), get("index"));
        let (field, value, anchor) = (get("field"), get("value"), get("anchor"));
        let Some(kind) = WikiKind::from_key(&kind_raw) else {
            reject(
                self,
                format!("{kind_raw:?} is not a wiki kind (spell, feat, item…)"),
                cx,
            );
            return;
        };
        if index.is_empty() || field.is_empty() || value.is_empty() {
            reject(
                self,
                "kind, index, field and value are all required".to_string(),
                cx,
            );
            return;
        }
        let Some(root) = self.campaign_root.clone() else {
            reject(
                self,
                "no campaign open — rulings save to the campaign's house-rules.json (ctrl-O)"
                    .to_string(),
                cx,
            );
            return;
        };
        let rule_field = match parse_rule_field(&field, &value) {
            Ok(f) => f,
            Err(e) => {
                reject(self, e, cx);
                return;
            }
        };
        let source = if anchor.is_empty() {
            note_path.to_string()
        } else {
            format!("{note_path}#{anchor}")
        };
        let path = crate::session::campaign_overrides_path(&root);
        let mut ov = match Overrides::load(&path) {
            Ok(ov) => ov,
            Err(e) => {
                reject(
                    self,
                    format!(
                        "{} won't parse ({e}) — fix or remove it first",
                        path.display()
                    ),
                    cx,
                );
                return;
            }
        };
        let entry = Override {
            kind,
            index: index.clone(),
            field: rule_field,
            source,
        };
        let (f_label, f_value, cited) = (
            entry.field.label().to_string(),
            entry.field.value_text(),
            entry.source.clone(),
        );
        let replaced = ov
            .entries
            .iter_mut()
            .find(|o| o.kind == kind && o.index == index && o.field.label() == entry.field.label())
            .is_some_and(|o| {
                *o = entry.clone();
                true
            });
        if !replaced {
            ov.entries.push(entry);
        }
        if let Err(e) = ov.save(&path) {
            reject(self, format!("writing {} failed: {e}", path.display()), cx);
            return;
        }
        self.status = Some(
            format!(
                "ruled {}:{index} {} = {} — cited {} (saved to {}; reopen the campaign to fold it in)",
                kind.label(),
                f_label,
                f_value,
                cited,
                path.display(),
            )
            .into(),
        );
        cx.notify();
    }

    pub(crate) fn selected_detail(&self, cx: &App) -> Option<Detail> {
        let &row_i = self.hits.get(self.sel)?;
        self.detail_for_row(row_i, cx)
    }

    /// The detail record for one index row (the selection, or a pinned
    /// entry in compare mode).
    pub(crate) fn detail_for_row(&self, row_i: usize, cx: &App) -> Option<Detail> {
        let row = self.index.row(row_i);
        let lib = self.library.read(cx);
        let entry = find_entry(&self.corpus, lib, row.id.kind, &row.id.index);
        let summary = entry
            .as_ref()
            .map_or_else(|| row.summary.clone(), |e| e.summary());
        // Spell header badges: the corpus dc_type index is a Score
        // ("dex"), and sheet custom spells carry SpellType::Saving.
        let (save, conc) = entry.as_ref().map_or((None, false), |e| match e {
            WikiEntry::Spell(s) => (
                s.dc.as_ref()
                    .and_then(|dc| dc.dc_type.index.parse::<Score>().ok())
                    .map(|sc| sc.to_string()),
                s.concentration,
            ),
            WikiEntry::CustomSpell(s) => (
                match s.spell_type {
                    SpellType::Saving { dc_type, .. } => Some(dc_type.to_string()),
                    _ => None,
                },
                s.concentration,
            ),
            _ => (None, false),
        });
        // Tabular stat ledger: compact key/value pairs from the row's
        // facet bag (display values from the entry where it resolves),
        // for the 4-column mono strip. Computed before `entry` moves.
        let mut stats = stat_strip(&row.facets, entry.as_ref());
        // Class casting: the grid shows the ability and the caster
        // kind ("Charisma (Half)"), derived from the level rows' slot
        // progression — the boolean facet alone is not display value.
        if row.id.kind == WikiKind::Class {
            let ability = match entry.as_ref() {
                Some(WikiEntry::Class(c)) => c
                    .spellcasting
                    .as_ref()
                    .and_then(|sc| sc.spellcasting_ability.as_ref())
                    .map(|a| a.name.clone()),
                _ => None,
            };
            if let Some(ability) = ability {
                // Highest slot level the class ever unlocks, and the
                // level it first appears at, classify the caster.
                let slots_of =
                    |sc: &blackletter_types::database::level::SpellcastingProgression| -> [i32; 9] {
                        [
                            sc.spell_slots_level_1.unwrap_or(0),
                            sc.spell_slots_level_2.unwrap_or(0),
                            sc.spell_slots_level_3.unwrap_or(0),
                            sc.spell_slots_level_4.unwrap_or(0),
                            sc.spell_slots_level_5.unwrap_or(0),
                            sc.spell_slots_level_6.unwrap_or(0),
                            sc.spell_slots_level_7.unwrap_or(0),
                            sc.spell_slots_level_8.unwrap_or(0),
                            sc.spell_slots_level_9.unwrap_or(0),
                        ]
                    };
                let top = self
                    .corpus
                    .levels
                    .iter()
                    .filter(|l| l.class.index == row.id.index && l.subclass.is_none())
                    .filter_map(|l| {
                        l.spellcasting.as_ref().and_then(|sc| {
                            let arr = slots_of(sc);
                            (1..=9).rev().find(|i| arr[*i - 1] > 0)
                        })
                    })
                    .max();
                let kind = match top {
                    Some(9) => "Full",
                    Some(6) | Some(7) | Some(8) => "Three-Quarters",
                    Some(5) => "Half",
                    Some(1..=4) => {
                        // Warlock pact magic: one slot column at a time.
                        let rows: Vec<_> = self
                            .corpus
                            .levels
                            .iter()
                            .filter(|l| l.class.index == row.id.index && l.subclass.is_none())
                            .filter_map(|l| l.spellcasting.as_ref())
                            .collect();
                        if rows
                            .iter()
                            .all(|sc| slots_of(sc).iter().filter(|&&n| n > 0).count() <= 1)
                        {
                            "Pact"
                        } else {
                            "Cantrip-only"
                        }
                    }
                    _ => "Cantrip-only",
                };
                if let Some(cell) = stats.iter_mut().find(|(k, _)| k == "Casting") {
                    cell.1 = format!("{ability} ({kind})");
                }
            } else if let Some(cell) = stats.iter_mut().find(|(k, _)| k == "Casting") {
                cell.1 = "None".into();
            }
        }
        // The material component belongs in the grid, not in a run-on
        // prose line.
        if let Some(WikiEntry::Spell(sp)) = entry.as_ref()
            && let Some(m) = &sp.material
        {
            stats.push(("Material".into(), m.clone()));
        }
        // The stat block is the single source of truth: drop the
        // engine's run-on "Casting: ... Range: ... Components: ..."
        // header line from the prose (it duplicates the grid).
        let mut paragraphs = entry.map_or_else(Vec::new, |e| e.detail());
        if matches!(row.id.kind, WikiKind::Spell)
            && paragraphs
                .first()
                .is_some_and(|l| l.starts_with("Casting: "))
        {
            paragraphs.remove(0);
        }
        // Prose through the markdown block tree: SRD/pack desc
        // paragraphs join as blank-line-separated markdown; campaign
        // bodies render through the same tree (their wikilink spans
        // keep the click path via campaign_body).
        // Campaign notes render through the same markdown tree: the
        // renderer flags [[wikilink]] runs, and the GUI routes those
        // through CampaignLink (the same click path as the span view).
        let blocks = if row.id.layer == SourceLayer::Campaign {
            self.campaign
                .as_ref()
                .and_then(|ci| {
                    ci.notes()
                        .iter()
                        .find(|n| n.path == row.id.index)
                        .and_then(|n| ci.body(n))
                })
                .map_or_else(Vec::new, |body| {
                    blackletter_types::wiki::markdown::render(&body)
                })
        } else {
            blackletter_types::wiki::markdown::render(&paragraphs.join("\n\n"))
        };
        let resolve = |refs: &[WikiRef]| -> Vec<(WikiKind, String, String)> {
            refs.iter()
                .filter_map(|t| {
                    self.index
                        .find(t.0, &t.1)
                        .map(|j| (t.0, t.1.clone(), self.index.row(j).name.clone()))
                })
                .collect()
        };
        let links = resolve(&row.links_out);
        // Backlinks split by layer: campaign rows become the citation
        // block on SRD/library rows (`mentioned in: <path>`, max 5),
        // everything else stays a 'linked from' chip.
        let mut back: Vec<(WikiKind, String, String)> = Vec::new();
        let mut citations: Vec<(WikiKind, String)> = Vec::new();
        for &j in self.index.backlinks(&(row.id.kind, row.id.index.clone())) {
            let r = self.index.row(j as usize);
            if r.id.layer == SourceLayer::Campaign && row.id.layer != SourceLayer::Campaign {
                if citations.len() < 5 {
                    citations.push((r.id.kind, r.id.index.clone()));
                }
            } else {
                back.push((r.id.kind, r.id.index.clone(), r.name.clone()));
            }
        }
        // Campaign rows: the note body, rendered from the vault through
        // the layer (file I/O, frontmatter-stripped, path-confined).
        let campaign_body = if row.id.layer == SourceLayer::Campaign {
            self.campaign
                .as_ref()
                .and_then(|ci| {
                    ci.notes()
                        .iter()
                        .find(|n| n.path == row.id.index)
                        .and_then(|n| ci.body(n))
                })
                .map(|body| split_body_spans(&body, |target| self.wikilink_resolvable(target)))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Class/subclass rows carry the 1-20 progression ledger. The
        // class page shows the base-class rows; a chosen subclass
        // overlays its own level rows (3/7/15/20) so the generic SRD
        // "Sacred Oath feature" placeholders swap for real names.
        let overlay = self.overlay.as_deref();
        let mut progression: Vec<ProgressRow> = match row.id.kind {
            WikiKind::Class | WikiKind::Subclass => {
                let base: Vec<&_> = self
                    .corpus
                    .levels
                    .iter()
                    .filter(|l| match row.id.kind {
                        WikiKind::Class => l.class.index == row.id.index && l.subclass.is_none(),
                        _ => l.subclass.as_ref().is_some_and(|s| s.index == row.id.index),
                    })
                    .collect();
                // Subclass overlay rows (class pages only): the chosen
                // subclass's own level rows, keyed by level.
                let sub_rows: std::collections::HashMap<i32, &_> = overlay
                    .filter(|_| row.id.kind == WikiKind::Class)
                    .map(|sc| {
                        self.corpus
                            .levels
                            .iter()
                            .filter(|l| {
                                l.class.index == row.id.index
                                    && l.subclass.as_ref().is_some_and(|s| s.index == sc)
                            })
                            .map(|l| (l.level, l))
                            .collect()
                    })
                    .unwrap_or_default();
                base.into_iter()
                    .map(|l| {
                        let mut slots = [0; 9];
                        if let Some(sc) = &l.spellcasting {
                            for (i, n) in [
                                sc.spell_slots_level_1,
                                sc.spell_slots_level_2,
                                sc.spell_slots_level_3,
                                sc.spell_slots_level_4,
                                sc.spell_slots_level_5,
                                sc.spell_slots_level_6,
                                sc.spell_slots_level_7,
                                sc.spell_slots_level_8,
                                sc.spell_slots_level_9,
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                slots[i] = n.unwrap_or(0);
                            }
                        }
                        // Overlay: the base row keeps its real
                        // features; only the generic SRD placeholder
                        // ("Sacred Oath feature") is dropped, replaced
                        // by the subclass row's actual features.
                        let sub = sub_rows.get(&l.level);
                        let mut feats: Vec<(&str, &str, bool)> = l
                            .features
                            .iter()
                            .filter(|f| !sub.is_some_and(|_| f.name.ends_with(" feature")))
                            .map(|f| (f.name.as_str(), f.index.as_str(), false))
                            .collect();
                        if let Some(sr) = sub {
                            feats.extend(
                                sr.features
                                    .iter()
                                    .map(|f| (f.name.as_str(), f.index.as_str(), true)),
                            );
                        }
                        let features = feats
                            .into_iter()
                            .map(|(name, index, from_sub)| {
                                let target = self
                                    .index
                                    .find(WikiKind::Feature, index)
                                    .map(|_| (WikiKind::Feature, index.to_string()));
                                (name.to_string(), target, from_sub)
                            })
                            .collect();
                        ProgressRow {
                            level: l.level,
                            prof: l.prof_bonus,
                            slots,
                            features,
                        }
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        progression.sort_by_key(|p| p.level);
        // Warlock-style pact magic: every level fills exactly one
        // slot column, and which column moves up the ladder (1st at
        // L1, 2nd at L2..4, ...). The ledger then labels the columns
        // "Slots" and marks the active slot level per row.
        let pact = {
            let casting: Vec<&ProgressRow> = progression
                .iter()
                .filter(|r| r.slots.iter().any(|&n| n > 0))
                .collect();
            !casting.is_empty()
                && casting
                    .iter()
                    .all(|r| r.slots.iter().filter(|&&n| n > 0).count() == 1)
                && casting.len() > 3
        };
        // Sheet-aware overlay: known badge + clone-and-diff effect preview.
        let (on_sheet, delta) =
            self.root
                .as_ref()
                .and_then(|r| r.upgrade())
                .map_or((None, Vec::new()), |root| {
                    root.read(cx)
                        .sheet_view()
                        .map_or((None, Vec::new()), |sheet| {
                            let sheet = sheet.read(cx);
                            let known =
                                map_pick_kind(row.id.kind).map(|k| sheet.knows_entry(k, &row.name));
                            let d = match map_pick_kind(row.id.kind) {
                                Some(k) if known == Some(false) => {
                                    sheet.preview_add(k, &row.id.index)
                                }
                                _ => Vec::new(),
                            };
                            (known, d)
                        })
                });
        let house_rules =
            self.corpus
                .house_rules
                .get(&row.id.index)
                .map_or_else(Vec::new, |notes| {
                    notes
                        .iter()
                        .map(|n| (n.field.clone(), n.value.clone(), n.source.clone()))
                        .collect()
                });
        Some(Detail {
            pinned: self.pinned.contains(&(row.id.kind, row.id.index.clone())),
            on_sheet,
            delta,
            addable: map_pick_kind(row.id.kind).is_some(),
            progression,
            pact,
            sheet_level: self
                .sheet_char
                .as_ref()
                .and_then(|c| {
                    c.classes
                        .classes
                        .iter()
                        .find(|cl| cl.class.index() == row.id.index)
                        .map(|cl| cl.level.0 as i32)
                })
                .unwrap_or(0),
            subclasses: match row.id.kind {
                WikiKind::Class => self
                    .corpus
                    .classes
                    .iter()
                    .find(|c| c.index == row.id.index)
                    .map(|c| {
                        c.subclasses
                            .iter()
                            .map(|sc| (sc.index.clone(), sc.name.clone()))
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            },
            pivots: if row.id.kind == WikiKind::Class {
                let count = |k: WikiKind| {
                    (0..self.index.rows().len())
                        .filter(|&j| {
                            let r = self.index.row(j);
                            r.id.kind == k
                                && r.facets
                                    .spell
                                    .as_ref()
                                    .is_some_and(|f| f.classes.iter().any(|c| c == &row.id.index))
                                || r.facets.feature.as_ref().is_some_and(|f| {
                                    f.class.as_deref() == Some(row.id.index.as_str())
                                })
                        })
                        .count()
                };
                let mut p: Vec<(String, String, usize)> = Vec::new();
                let spells = count(WikiKind::Spell);
                if spells > 0 {
                    p.push((
                        format!("Spell List ({spells}) [shift-s]"),
                        format!("kind:spell class:{}", row.id.index),
                        spells,
                    ));
                }
                let feats = count(WikiKind::Feature);
                if feats > 0 {
                    p.push((
                        format!("Class Features ({feats})"),
                        format!("kind:feature class:{}", row.id.index),
                        feats,
                    ));
                }
                p
            } else {
                Vec::new()
            },
            kind_label: row.id.kind.label(),
            layer: match row.id.layer {
                SourceLayer::Srd => "SRD",
                SourceLayer::Pack => "pack",
                SourceLayer::Custom => "custom",
                // The badge carries the provenance; the pane renders
                // the note body (campaign_body) instead of SRD prose.
                SourceLayer::Campaign => "campaign",
            },
            name: row.name.clone(),
            save,
            conc,
            summary,
            paragraphs,
            links,
            back,
            house_rules,
            campaign_body,
            citations,
            lineage: row.lineage.clone(),
            tree: {
                // The innermost tier with siblings: the subclass kit,
                // the parent feature's variants, the school's level
                // bucket — whatever tier this entry actually lives in.
                let inner = row.lineage.iter().rev().find(|s| !s.siblings.is_empty());
                inner
                    .map(|seg| {
                        seg.siblings
                            .iter()
                            .map(|s| {
                                let name = self.index.find(s.0, &s.1).map_or_else(
                                    || s.1.clone(),
                                    |j| self.index.row(j).name.clone(),
                                );
                                (s.0, s.1.clone(), name)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            },
            self_ref: (row.id.kind, row.id.index.clone()),
            stats,
            blocks,
            kind: row.id.kind,
        })
    }

    /// Cut to `max` chars with an ellipsis BEFORE layout: gpui's
    /// `truncate` lays out the whole string and then clips it, so an
    /// unclipped 200-char summary pays triple the text-layout cost of
    /// the ~70 chars the 430px column can actually show.
    fn clip(s: &str, max: usize) -> String {
        if s.chars().count() <= max {
            return s.to_string();
        }
        let cut: String = s.chars().take(max).collect();
        format!("{}…", cut.trim_end())
    }

    fn row_button(
        name: String,
        summary: String,
        save: Option<String>,
        conc: bool,
        slot: usize,
        active: bool,
    ) -> Stateful<Div> {
        // Uniform 2-line rows (design-language.md §5): name over muted
        // metadata. The virtualized list measures the first row and
        // assumes the rest match, so the meta line is always rendered
        // (empty summaries get a space, never a collapsed line).
        div()
            .id(("wiki-row", slot))
            .cursor_pointer()
            .px_2()
            .py_1()
            .rounded_md()
            .when(active, |d| d.bg(theme::raised()))
            .when(!active, |d| d.hover(|d| d.bg(theme::surface_alt())))
            .child(
                div()
                    .flex()
                    .gap_2()
                    // Selection cursor (design-language.md §4): the 2px
                    // bar always occupies its slot — only the fill toggles,
                    // so selecting never nudges the title right.
                    .child(
                        div()
                            .w(px(2.))
                            .h_full()
                            .when(active, |d| d.bg(theme::accent())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(gpui::px(1.))
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .items_center()
                                    // Fixed line height keeps every row
                                    // the same height whether or not it
                                    // carries pills (uniform_list rule).
                                    .h(px(18.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(theme::text())
                                            .child(Self::clip(&name, 60)),
                                    )
                                    .when_some(save, |d, s| d.child(pill(s, theme::arcane())))
                                    .when(conc, |d| {
                                        d.child(pill(SharedString::from("conc"), theme::warn()))
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .truncate()
                                    .child({
                                        let s = Self::clip(&summary, 90);
                                        if s.is_empty() { " ".to_string() } else { s }
                                    }),
                            ),
                    ),
            )
            .on_click(move |_, window, cx| {
                window.dispatch_action(Box::new(RowSelected { ix: slot }), cx);
            })
    }
}

/// Parse a ruling form's (field, value) text pair into a typed
/// [`RuleField`], mirroring the house-rules JSON shapes so the written
/// file passes `blackletter house-rules <file>` validation. Errors name
/// the expected shape.
fn parse_rule_field(field: &str, value: &str) -> Result<RuleField, String> {
    let key = field.trim().to_lowercase().replace('_', " ");
    let text = value.trim();
    let bool_of = |v: &str| -> Result<bool, String> {
        match v.to_lowercase().as_str() {
            "yes" | "true" | "1" => Ok(true),
            "no" | "false" | "0" => Ok(false),
            _ => Err(format!("{field:?} wants yes/no, got {v:?}")),
        }
    };
    match key.as_str() {
        "level" => text
            .parse::<i64>()
            .map(RuleField::Level)
            .map_err(|_| format!("{field:?} wants a spell level (0-9), got {value:?}")),
        "casting time" => Ok(RuleField::CastingTime(value.to_string())),
        "range" => Ok(RuleField::Range(value.to_string())),
        "duration" => Ok(RuleField::Duration(value.to_string())),
        "concentration" | "conc" => bool_of(text).map(RuleField::Concentration),
        "ritual" => bool_of(text).map(RuleField::Ritual),
        "components" => {
            let comps: Vec<String> = value
                .split(',')
                .map(|c| c.trim().to_uppercase())
                .filter(|c| !c.is_empty())
                .collect();
            if comps.is_empty() {
                Err(format!("{field:?} wants a list like \"V, S, M\""))
            } else {
                Ok(RuleField::Components(comps))
            }
        }
        "material" => Ok(RuleField::Material(value.to_string())),
        "desc" | "description" => Ok(RuleField::Desc(vec![value.to_string()])),
        _ => Err(format!(
            "unknown field {field:?} — try level, casting time, range, duration, \
             concentration, ritual, components, material, description"
        )),
    }
}

/// Semantic pill (design-language.md §4): 15% tint fill under
/// semantic-color text; WCAG holds because the text sits on the
/// underlying pane, the tint only tints it.
fn pill(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
    div()
        .h(gpui::px(design::BADGE))
        .px(gpui::px(design::SPACE_2))
        .flex()
        .items_center()
        .rounded_full()
        .bg(theme::tint(color, 0.15))
        .text_xs()
        .text_color(color)
        .child(text.into())
}

/// Split a note body into lines of spans, marking `[[wikilink]]` runs
/// clickable when `clickable` accepts their anchor-stripped target.
/// Everything else (markdown, unresolved links) renders as plain text.
fn split_body_spans(body: &str, clickable: impl Fn(&str) -> bool) -> Vec<Vec<BodySpan>> {
    let mut lines: Vec<Vec<BodySpan>> = Vec::new();
    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut spans: Vec<BodySpan> = Vec::new();
        let mut rest = line;
        while let Some(open) = rest.find("[[") {
            if open > 0 {
                spans.push(BodySpan {
                    text: rest[..open].to_string(),
                    link: None,
                });
            }
            let after = &rest[open + 2..];
            let Some(close) = after.find("]]") else {
                spans.push(BodySpan {
                    text: rest[open..].to_string(),
                    link: None,
                });
                rest = "";
                break;
            };
            let inner = &after[..close];
            let target = inner.split('#').next().unwrap_or(inner).trim();
            if !target.is_empty() && clickable(target) {
                spans.push(BodySpan {
                    text: format!("[[{inner}]]"),
                    link: Some(target.to_string()),
                });
            } else {
                spans.push(BodySpan {
                    text: format!("[[{inner}]]"),
                    link: None,
                });
            }
            rest = &after[close + 2..];
        }
        if !rest.is_empty() {
            spans.push(BodySpan {
                text: rest.to_string(),
                link: None,
            });
        }
        if !spans.is_empty() {
            lines.push(spans);
        }
    }
    lines
}

/// "dex" -> "Dex" for save pills.
fn cap_save(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(c) = out.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    out
}

/// The detail pane's tabular stat ledger: short key/value pairs from
/// the facet bag. Four columns max per row in the GUI; order is the
/// reading order (what you check first).
fn stat_strip(
    f: &blackletter_types::wiki::FacetBag,
    entry: Option<&WikiEntry>,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(s) = &f.spell {
        // Display values, not facet buckets: the corpus strings ("1
        // action", "60 feet", "Instantaneous") when the entry resolves;
        // the bucket only as fallback.
        let (cast, range, dur) = match entry {
            Some(WikiEntry::Spell(sp)) => (
                sp.casting_time.clone(),
                sp.range.clone(),
                sp.duration.clone(),
            ),
            Some(WikiEntry::CustomSpell(sp)) => {
                (sp.cast_time.clone(), sp.range.clone(), sp.duration.clone())
            }
            _ => (
                format!("{:?}", s.casting).to_lowercase(),
                format!("{:?}", s.range).to_lowercase(),
                format!("{:?}", s.duration).to_lowercase(),
            ),
        };
        out.push(("Level".into(), format!("{}", s.level)));
        out.push(("School".into(), cap_save(&s.school)));
        out.push(("Casting".into(), cast));
        out.push(("Range".into(), range));
        out.push(("Duration".into(), dur));
        if s.concentration {
            out.push(("Conc".into(), "yes".into()));
        }
        if s.ritual {
            out.push(("Ritual".into(), "yes".into()));
        }
        if !s.components.is_empty() {
            out.push(("Comp".into(), s.components.join("/")));
        }
        if let Some(a) = &s.aoe {
            out.push(("AoE".into(), a.clone()));
        }
        if !s.damage_types.is_empty() {
            out.push(("Damage".into(), s.damage_types.join(", ")));
        }
        if !s.saves.is_empty() {
            out.push((
                "Save".into(),
                s.saves
                    .iter()
                    .map(|s| cap_save(s))
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
    }
    if let Some(x) = &f.feature {
        out.push(("Level".into(), format!("{}", x.level)));
        if let Some(c) = &x.class {
            out.push(("Class".into(), c.clone()));
        }
        if let Some(sc) = &x.subclass {
            out.push(("Subclass".into(), sc.clone()));
        }
        if x.has_prereqs {
            out.push(("Prereq".into(), "yes".into()));
        }
    }
    if let Some(x) = &f.feat
        && !x.prereqs.is_empty()
    {
        let p: Vec<String> = x
            .prereqs
            .iter()
            .map(|(k, v)| {
                if *v > 0 {
                    format!("{k} {v}")
                } else {
                    k.clone()
                }
            })
            .collect();
        out.push(("Prereq".into(), p.join(", ")));
    }
    if let Some(x) = &f.item {
        out.push(("Category".into(), x.category.clone()));
        if let Some(wc) = &x.weapon_category {
            out.push(("Type".into(), wc.clone()));
        }
        if let Some(ac) = &x.armor_category {
            out.push(("Type".into(), ac.clone()));
        }
        if let Some(c) = x.cost_cp {
            // Canonical coin rendering from exact copper: the largest
            // denomination that divides the value evenly (the SRD's
            // own unit for that row: 1 sp stays 1 sp, not 0.1 gp).
            let label = blackletter_types::sheet::purse::Coin::DESC
                .iter()
                .find(|coin| c % coin.cp_value() == 0)
                .map_or_else(
                    || format!("{c} cp"),
                    |coin| format!("{} {}", c / coin.cp_value(), coin.label()),
                );
            out.push(("Cost".into(), label));
        }
        if let Some(w) = x.weight_lb {
            out.push(("Weight".into(), format!("{w} lb")));
        }
        if let Some(ac) = x.ac {
            out.push(("AC".into(), ac.to_string()));
        }
        if let Some(d) = &x.damage_type {
            out.push(("Damage".into(), d.clone()));
        }
        if !x.properties.is_empty() {
            out.push(("Props".into(), x.properties.join(", ")));
        }
    }
    if let Some(x) = &f.magic_item {
        out.push(("Rarity".into(), cap_save(&x.rarity)));
        out.push(("Category".into(), x.category.clone()));
        out.push((
            "Attune".into(),
            if x.attunement { "required" } else { "no" }.into(),
        ));
    }
    if let Some(x) = &f.race {
        out.push(("Size".into(), x.size.clone()));
        out.push(("Speed".into(), format!("{}", x.speed)));
        if !x.ability_bonuses.is_empty() {
            out.push(("ASB".into(), x.ability_bonuses.join(", ")));
        }
    }
    if let Some(x) = &f.class {
        out.push(("Hit Die".into(), format!("d{}", x.hit_die)));
        // Saves live in the prose sentence ("Saving throw
        // proficiencies: WIS, CHA") — the grid must not repeat it.
        // Casting shows the ability + caster kind, not a boolean;
        // `caster_kind` (from the level rows) fills in the half/full/
        // third/pact qualifier.
        out.push((
            "Casting".into(),
            if x.caster {
                "casting".into()
            } else {
                "none".into()
            },
        ));
    }
    if let Some(x) = &f.monster {
        out.push(("CR".into(), cr_label(x.cr)));
        if !x.r#type.is_empty() {
            let t = match (x.r#type.as_str(), x.subtype.as_str()) {
                (t, "") => t.to_string(),
                (t, s) => format!("{t} ({s})"),
            };
            out.push(("Type".into(), t));
        }
        out.push(("Size".into(), x.size.clone()));
        if let Some(w) = x.walk_speed {
            out.push(("Speed".into(), format!("{w} ft")));
        }
    }
    out
}

fn toggle_str(v: &mut Vec<String>, s: &str) {
    match v.iter().position(|x| x == s) {
        Some(i) => {
            v.remove(i);
        }
        None => v.push(s.to_string()),
    }
}

fn toggle_num<T: std::cmp::PartialEq + std::str::FromStr + Ord>(v: &mut Vec<T>, s: &str) {
    let Ok(n) = s.parse() else { return };
    match v.iter().position(|x| *x == n) {
        Some(i) => {
            v.remove(i);
        }
        None => {
            v.push(n);
            v.sort();
        }
    }
}

fn tri_of(t: Tri) -> Option<bool> {
    match t {
        Tri::Any => None,
        Tri::Yes => Some(true),
        Tri::No => Some(false),
    }
}

fn tri_cycle(t: Tri, value: &str) -> Tri {
    let clicked = if value == "yes" { Tri::Yes } else { Tri::No };
    if t == clicked { Tri::Any } else { clicked }
}

fn casting_bucket(value: &str) -> CastingBucket {
    match value {
        "action" => CastingBucket::Action,
        "bonus-action" => CastingBucket::BonusAction,
        "reaction" => CastingBucket::Reaction,
        _ => CastingBucket::Longer,
    }
}

fn attack_of(value: &str) -> AttackFilter {
    match value {
        "attack" => AttackFilter::Attack,
        "save" => AttackFilter::Save,
        _ => AttackFilter::Neither,
    }
}

fn range_of(value: &str) -> RangeBucket {
    match value {
        "touch" => RangeBucket::SelfTouch,
        "short" => RangeBucket::Short,
        _ => RangeBucket::Long,
    }
}

fn duration_of(value: &str) -> DurationBucket {
    match value {
        "instant" => DurationBucket::Instant,
        "concentration" => DurationBucket::Concentration,
        _ => DurationBucket::Timed,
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

impl Render for WikiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Elements that need `cx.listener` are built in loops, not
        // iterator closures: their concrete `Stateful<Div>` type is fine
        // but a closure would still fight the `&mut Context` borrow.
        // Pin-strip tabs build up front for the same reason.
        let mut pin_tabs: Vec<_> = Vec::new();
        for (i, (k, idx)) in self.pinned.iter().enumerate() {
            let (k, idx) = (*k, idx.clone());
            let name = self
                .index
                .find(k, &idx)
                .map_or_else(|| idx.clone(), |j| self.index.row(j).name.clone());
            let tab = div()
                .id(("wiki-pin", i))
                .cursor_pointer()
                .px_2()
                .h(px(20.))
                .rounded_md()
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .text_xs()
                .text_color(theme::text())
                .flex()
                .items_center()
                .gap_1()
                .child(name)
                .child(
                    div()
                        .id(("wiki-pin-x", i))
                        .cursor_pointer()
                        .text_color(theme::faint())
                        .child("×")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.unpin(i, cx);
                            // The tab's own click would also jump.
                            cx.stop_propagation();
                        })),
                )
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.focus_pin(i, cx);
                }));
            pin_tabs.push(tab.into_any_element());
        }

        // Inline filter chips for the query strip (the AST rendered as
        // removable chips). Built up front: the loop borrows self.
        let mut strip_chips: Vec<_> = Vec::new();
        for (gi, (g, v)) in self.strip_chips().iter().enumerate() {
            let (g, v) = (*g, v.clone());
            strip_chips.push(
                div()
                    .id(("wiki-strip-chip", gi))
                    .cursor_pointer()
                    .px_1p5()
                    .h(px(20.))
                    .rounded_full()
                    .bg(theme::tint(theme::accent(), 0.14))
                    .border_1()
                    .border_color(theme::border_strong())
                    .text_xs()
                    .text_color(theme::text())
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(v.clone())
                    .child(div().text_color(theme::muted()).child("×"))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.remove_chip(g, &v, cx);
                    }))
                    .into_any_element(),
            );
        }

        // Breadcrumb bar: the selected row's canonical lineage, each
        // segment jumpable (entry segments) with a ▾ sibling popover.
        // The kind tag sits at the bar's right edge (it used to lead
        // the list and shift every crumb as you navigated); the entry
        // itself closes the path: Evocation > Lv 3 > Fireball.
        let mut crumbs: Vec<_> = Vec::new();
        let sel_kind = self.sel_row().map(|row| self.index.row(row).id.kind);
        let kind_tag: AnyElement = sel_kind.map_or_else(
            || div().into_any_element(),
            |k| {
                let mut root = k.label().to_string();
                if let Some(c) = root.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(root)
                    .into_any_element()
            },
        );
        let sel_lineage: Vec<blackletter_types::wiki::lineage::LineageSeg> = self
            .sel_row()
            .map(|row| self.index.row(row).lineage.clone())
            .unwrap_or_default();
        for (tier, seg) in sel_lineage.iter().enumerate() {
            let jumpable = seg.entry.is_some();
            let has_sibs = !seg.siblings.is_empty();
            let open = self.popover == Some(tier);
            let seg_el = div()
                .id(("wiki-crumb", tier))
                .when(jumpable, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.pick_breadcrumb(tier, cx);
                        }))
                })
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(if jumpable {
                    theme::subtext()
                } else {
                    theme::muted()
                })
                .child(seg.label.clone())
                .when(has_sibs, |d| {
                    d.child(
                        div()
                            .id(("wiki-crumb-chev", tier))
                            .cursor_pointer()
                            .text_color(if open {
                                theme::accent()
                            } else {
                                theme::faint()
                            })
                            .child(if open { "▴" } else { "▾" })
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.toggle_popover(tier, cx);
                                cx.stop_propagation();
                            })),
                    )
                });
            crumbs.push(seg_el.into_any_element());
        }
        // The entry itself closes the path (Spell > Evocation > Lv 3 >
        // Acid Arrow): the leaf crumb, no chevron, current color.
        if let Some(row) = self.sel_row() {
            crumbs.push(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight(600.0))
                    .text_color(theme::text())
                    .child(self.index.row(row).name.clone())
                    .into_any_element(),
            );
        }

        // The kind rail lives in its own cached entity.
        if self.rail_panel.is_none() {
            let panel = cx.new(|_app| RailPanel {
                counts: self.counts.clone(),
                vault: self.vault_counts.clone(),
                selected: self.filter.kinds.clone(),
                scroll: gpui::ScrollHandle::new(),
                last_selected: Vec::new(),
                saved: self.saved.clone(),
                saved_open: self.saved_open,
                vault_label: self
                    .campaign_root
                    .as_ref()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default()
                    .into(),
            });
            self.rail_panel = Some(panel);
            self.rail_sig = self.filter.kinds.clone();
        }
        // Saved queries ride the same push (s changes them).
        if self.saved_sig != self.saved {
            self.saved_sig = self.saved.clone();
            self.sync_rail(cx);
        }
        let rail_panel = self
            .rail_panel
            .clone()
            .expect("just built")
            .cached(StyleRefinement {
                size: SizeRefinement {
                    width: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(design::WIKI_RAIL)),
                    ))),
                    height: Length::Definite(DefiniteLength::Fraction(1.0)).into(),
                },
                ..Default::default()
            });
        // Facet chips live in their own entity (ChipPanel); the drawer
        // shows or hides the panel, the entity stays warm either way.
        if self.chips.is_none() {
            let panel = cx.new(|_app| ChipPanel::new());
            self.chips = Some(panel);
            self.sync_chips(cx);
        }
        let chip_panel = self.chips.clone().expect("just built");
        let chip_panel = chip_panel.cached(StyleRefinement {
            size: SizeRefinement {
                width: Some(Length::Definite(DefiniteLength::Fraction(1.0))),
                height: Some(Length::Definite(DefiniteLength::Absolute(
                    AbsoluteLength::Pixels(px(190.)),
                ))),
            },
            ..Default::default()
        });
        if self.detail_panel.is_none() {
            let panel = cx.new(|_app| DetailPanel::new());
            self.detail_panel = Some(panel);
            self.sync_detail(cx);
        }
        // Compare mode pushes the pinned entries' details into the
        // panel too (the matrix renders across them).
        let compare_details: Vec<Detail> = if self.compare {
            self.pinned
                .iter()
                .filter_map(|(k, idx)| {
                    let row = self.index.find(*k, idx)?;
                    self.detail_for_row(row, cx)
                })
                .collect()
        } else {
            Vec::new()
        };
        if self.compare_sig != (self.compare, self.diff_only, compare_details.clone()) {
            self.compare_sig = (self.compare, self.diff_only, compare_details.clone());
            if let Some(panel) = self.detail_panel.clone() {
                panel.update(cx, |p, cx| {
                    p.compare = self.compare;
                    p.diff_only = self.diff_only;
                    p.compare_details = compare_details.clone();
                    cx.notify();
                });
            }
        }
        let detail_panel = self
            .detail_panel
            .clone()
            .expect("just built")
            .cached(StyleRefinement {
                flex_grow: Some(1.),
                flex_shrink: Some(1.),
                min_size: SizeRefinement {
                    width: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(0.)),
                    ))),
                    height: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(0.)),
                    ))),
                },
                ..Default::default()
            });
        let total = self.hits.len();
        let filter_count = self.filter_count();
        let drawer_open = self.drawer;
        let compare_on = self.compare;
        let pins_n = self.pinned.len();
        let has_sheet = self.has_sheet;
        let owned_on = self.filter.lens == Some(Lens::Owned);
        let eligible_on = self.filter.lens == Some(Lens::Eligible);
        let popover = self.popover.map(|tier| {
            let sibs: Vec<(WikiKind, String, String, bool)> = self
                .sel_row()
                .and_then(|row| self.index.row(row).lineage.get(tier))
                .map(|seg| {
                    let cur = self.hits.get(self.sel).map(|&r| {
                        (
                            self.index.row(r).id.kind,
                            self.index.row(r).id.index.clone(),
                        )
                    });
                    seg.siblings
                        .iter()
                        .map(|s| {
                            let name = self
                                .index
                                .find(s.0, &s.1)
                                .map_or_else(|| s.1.clone(), |j| self.index.row(j).name.clone());
                            let current = cur == Some((s.0, s.1.clone()));
                            (s.0, s.1.clone(), name, current)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let rows: Vec<_> = sibs
                .into_iter()
                .enumerate()
                .map(|(slot, (kind, index, name, current))| {
                    let index = index.clone();
                    div()
                        .id(("wiki-sib", slot))
                        .flex_none()
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .when(!current, |d| d.hover(|dd| dd.bg(theme::surface())))
                        .when(current, |d| d.bg(theme::active()))
                        .text_color(if current {
                            theme::text()
                        } else {
                            theme::subtext()
                        })
                        .child(name)
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(
                                Box::new(SiblingPick {
                                    tier,
                                    kind,
                                    index: index.clone().into(),
                                }),
                                cx,
                            );
                        })
                })
                .collect();
            div()
                .absolute()
                .top(px(56.))
                .left(px(8.))
                .w(px(280.))
                .max_h(px(360.))
                .id("wiki-popover")
                .overflow_y_scroll()
                .bg(theme::surface_alt())
                .border_1()
                .border_color(theme::border_strong())
                .rounded_md()
                .py_1()
                .shadow_lg()
                .child(
                    div()
                        .flex_none()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(theme::dim())
                        .child("siblings"),
                )
                .children(rows)
        });
        let base = div()
            .track_focus(&self.focus_handle)
            // While the ruling form is open its context replaces both wiki
            // contexts at the root: a child overlay's key_context does not
            // shield it from ancestor bindings, and WIKI_CTX's printables
            // (j/k/i/p/r) would steal the form field's keystrokes.
            .key_context(if self.ruling.is_some() {
                FORM_CTX
            } else if self.insert {
                WIKI_INSERT_CTX
            } else {
                WIKI_CTX
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &WikiUp, _window, cx| {
                this.move_sel(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiDown, _window, cx| {
                this.move_sel(1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiAdd, _window, cx| {
                this.add_selected(cx);
            }))
            .on_action(cx.listener(Self::on_wiki_rule))
            .on_action(cx.listener(|this, _: &WikiPrevKind, _window, cx| {
                this.cycle_kind(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiNextKind, _window, cx| {
                this.cycle_kind(1, cx);
            }))
            .on_action(cx.listener(Self::on_wiki_insert))
            .on_action(cx.listener(Self::on_wiki_pin))
            .on_action(cx.listener(Self::on_wiki_filters))
            .on_action(cx.listener(Self::on_wiki_compare))
            .on_action(cx.listener(Self::on_wiki_diff_only))
            .on_action(cx.listener(|this, _: &WikiParent, _window, cx| {
                this.jump_parent(cx);
            }))
            .on_action(cx.listener(|this, _: &WikiSiblingPrev, _window, cx| {
                this.step_sibling(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiSiblingNext, _window, cx| {
                this.step_sibling(1, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiBack, window, cx| {
                this.history_step(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiForward, window, cx| {
                this.history_step(1, window, cx);
            }))
            .on_action(cx.listener(Self::on_save_query))
            .on_action(cx.listener(Self::on_escape))
            .on_action(cx.listener(|this, ev: &RowSelected, _window, cx| {
                this.sel = ev.ix.min(this.hits.len().saturating_sub(1));
                // A row click is an entry visit (user ruling): push
                // the mark so ctrl-o walks back through click-browsed
                // entries. Consecutive dedup keeps repeat clicks
                // cheap; j/k movement stays unrecorded.
                if let Some(&row_i) = this.hits.get(this.sel) {
                    let row = this.index.row(row_i);
                    this.push_jump_mark(&(row.id.kind, row.id.index.clone()));
                }
                this.sync_detail(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, ev: &ChipToggled, _window, cx| {
                this.toggle(ev.group, &ev.value, cx);
            }))
            .on_action(cx.listener(|this, ev: &OpenLink, _window, cx| {
                this.jump(&(ev.kind, ev.index.to_string()), cx);
            }))
            .on_action(cx.listener(|this, ev: &CampaignLink, _window, cx| {
                this.open_campaign_link(&ev.target, cx);
            }))
            .on_action(cx.listener(|this, ev: &RailPick, _window, cx| {
                this.select_kind(ev.kind, cx);
            }))
            .on_action(cx.listener(|this, ev: &CrumbPick, _window, cx| {
                this.pick_breadcrumb(ev.tier, cx);
            }))
            .on_action(cx.listener(|this, ev: &CrumbChevron, _window, cx| {
                this.toggle_popover(ev.tier, cx);
            }))
            .on_action(cx.listener(|this, ev: &SiblingPick, _window, cx| {
                this.pick_sibling(ev.tier, (ev.kind, ev.index.to_string()), cx);
            }))
            .on_action(cx.listener(|this, ev: &PinFocus, _window, cx| {
                this.focus_pin(ev.slot, cx);
            }))
            .on_action(cx.listener(|this, ev: &OverlayPick, _window, cx| {
                this.on_overlay_pick(ev, _window, cx);
            }))
            .on_action(cx.listener(|this, ev: &PivotQuery, _window, cx| {
                this.on_pivot_query(ev, _window, cx);
            }))
            .on_action(cx.listener(|this, _: &WikiSpellList, window, cx| {
                this.on_spell_list(&WikiSpellList, window, cx);
            }))
            .on_action(cx.listener(|this, ev: &ChipRemove, _window, cx| {
                this.remove_chip(ev.group, &ev.value, cx);
            }))
            .on_action(cx.listener(|this, ev: &SavedPick, _window, cx| {
                this.apply_saved(ev.slot, cx);
            }))
            .on_action(cx.listener(|this, _: &SavedToggle, _window, cx| {
                this.saved_open = !this.saved_open;
                this.sync_rail(cx);
                cx.notify();
            }))
            // The field_key_actions! macro deliberately omits the
            // destructive/caret keys (the sheet needs custom backspace);
            // the wiki registers them like the picker does. All of them
            // bail while the ruling form owns the keyboard: FORM_CTX
            // rebinds the same actions, and handlers bubble to
            // ancestors — unguarded, form keystrokes would edit the
            // wiki's own query strip.
            .on_action(
                cx.listener(|this, _: &crate::field::FieldBackspace, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().backspace();
                    after_wiki_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldDelete, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().delete_forward();
                    after_wiki_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().delete_word_back();
                    after_wiki_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldLeft, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().step_caret(-1);
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldRight, _window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    this.field_mut().step_caret(1);
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldSubmit, window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    // enter commits like esc leaves: refilter, then back to
                    // normal mode (text stays).
                    this.refilter(cx);
                    this.leave_insert(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldCancel, window, cx| {
                    if this.ruling.is_some() {
                        return;
                    }
                    // esc leaves insert mode; the text (and chips/DSL) stay.
                    this.leave_insert(window, cx);
                }),
            )
            // ---- unified query strip (36px): one field, inline chips,
            // fixed controls. The old stacked search + DSL pair is gone:
            // the strip IS the DSL mirror, and bare words still parse as
            // free-text terms. ----
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(design::WIKI_STRIP))
                    .child(
                        div()
                            .id("wiki-search-box")
                            .flex_1()
                            .min_w_0()
                            .h(px(24.))
                            .on_click(cx.listener(|this, _, window, _cx| {
                                this.insert = true;
                                let fh = this.focus_handle.clone();
                                window.focus(&fh, _cx);
                            }))
                            .child(FieldElement::new(cx.entity())),
                    )
                    .children(strip_chips)
                    .when_some(self.dsl_error.clone(), |d, e| {
                        d.child(div().text_xs().text_color(theme::danger()).child(e))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.insert {
                                theme::good()
                            } else {
                                theme::faint()
                            })
                            .child(self.status.clone().unwrap_or_else(|| {
                                if self.insert {
                                    SharedString::default()
                                } else {
                                    format!("{total} matches").into()
                                }
                            })),
                    )
                    // Filters [f] toggle: the badge counts active
                    // filters when the drawer is collapsed.
                    .child(
                        div()
                            .id("wiki-filters-toggle")
                            .cursor_pointer()
                            .px_2()
                            .h(px(24.))
                            .rounded_md()
                            .when(drawer_open, |d| d.bg(theme::active()))
                            .border_1()
                            .border_color(theme::border_strong())
                            .text_xs()
                            .text_color(theme::subtext())
                            .flex()
                            .items_center()
                            .gap_1()
                            .child("Filters [f]")
                            .when(!drawer_open && filter_count > 0, |d| {
                                d.child(pill(filter_count.to_string(), theme::accent()))
                            })
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.drawer = !this.drawer;
                                this.popover = None;
                                cx.notify();
                            })),
                    )
                    // Sheet-lens pills: only with a sheet in hand.
                    .when(has_sheet, |d| {
                        d.child(
                            div()
                                .id("wiki-lens-owned")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .px_2()
                                .h(px(24.))
                                .rounded_full()
                                .when(owned_on, |dd| dd.bg(theme::good()))
                                .text_xs()
                                .text_color(if owned_on {
                                    theme::accent_text()
                                } else {
                                    theme::muted()
                                })
                                .child("Owned")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.toggle(Group::Sheet, "owned", cx);
                                })),
                        )
                        .child(
                            div()
                                .id("wiki-lens-eligible")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .px_2()
                                .h(px(24.))
                                .rounded_full()
                                .when(eligible_on, |dd| dd.bg(theme::arcane()))
                                .text_xs()
                                .text_color(if eligible_on {
                                    theme::accent_text()
                                } else {
                                    theme::muted()
                                })
                                .child("Eligible")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.toggle(Group::Sheet, "eligible", cx);
                                })),
                        )
                    })
                    // Compare (N) [v].
                    .child(
                        div()
                            .id("wiki-compare-toggle")
                            .cursor_pointer()
                            .px_2()
                            .h(px(24.))
                            .rounded_md()
                            .when(compare_on, |d| d.bg(theme::active()))
                            .border_1()
                            .border_color(theme::border_strong())
                            .text_xs()
                            .text_color(theme::subtext())
                            .child(format!("Compare ({pins_n}) [v]"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.compare && this.pinned.len() < 2 {
                                    this.status = Some("compare needs two pins (p first)".into());
                                    cx.notify();
                                    return;
                                }
                                this.compare = !this.compare;
                                this.popover = None;
                                // Cached-panel repaint, as in on_wiki_compare.
                                window.refresh();
                                cx.notify();
                            })),
                    ),
            )
            // ---- collapsible facet drawer: the full chip grid docks
            // under the strip; f or esc folds it away. ----
            .when(drawer_open, |d| {
                d.child(
                    div()
                        .border_y_1()
                        .border_color(theme::border_strong())
                        .shadow_md()
                        .child(chip_panel.into_any_element()),
                )
            })
            // ---- the pane row: rail | results | detail + context rail.
            // Docked edge-to-edge with 1px hairlines (§2). ----
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().bg(theme::surface()).p_1().min_h_0().child(rail_panel))
                    .child(div().w(px(1.)).bg(theme::border()))
                    // Hit list: virtualized — only visible rows are
                    // built, laid out, and painted per frame.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(design::WIKI_LIST))
                            .min_h_0()
                            .bg(theme::surface())
                            .p_1()
                            .child(
                                uniform_list("wiki-rows", total, {
                                    let hits = self.hits.clone();
                                    let index = std::sync::Arc::clone(&self.index);
                                    let sel = self.sel;
                                    move |range: std::ops::Range<usize>, _window, _cx| {
                                        range
                                            .map(|slot| {
                                                let r = index.row(hits[slot]);
                                                let (save, conc) = r.facets.spell.as_ref().map_or(
                                                    (None, false),
                                                    |f| {
                                                        (
                                                            f.saves.first().map(|s| cap_save(s)),
                                                            f.concentration,
                                                        )
                                                    },
                                                );
                                                Self::row_button(
                                                    r.name.clone(),
                                                    r.summary.clone(),
                                                    save,
                                                    conc,
                                                    slot,
                                                    slot == sel,
                                                )
                                            })
                                            .collect()
                                    }
                                })
                                .track_scroll(&self.list_scroll)
                                .size_full(),
                            ),
                    )
                    .child(div().w(px(1.)).bg(theme::border()))
                    // Detail pane: pin strip + breadcrumb bar ride the
                    // top of THIS column (scoped to the entry under
                    // inspection, not global chrome), then the cached
                    // DetailPanel (main column + context sub-rail).
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .relative()
                            .flex()
                            .flex_col()
                            .bg(theme::surface_alt())
                            .when(!pin_tabs.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .h(px(design::WIKI_PIN))
                                        .border_b_1()
                                        .border_color(theme::border())
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::dim())
                                                .child("pinned"),
                                        )
                                        .children(pin_tabs),
                                )
                            })
                            // Compare mode hides the breadcrumb bar:
                            // it tracks the list selection behind the
                            // matrix, which the matrix has replaced;
                            // the pin strip sits directly above it.
                            .when(!crumbs.is_empty() && !compare_on, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .h(px(design::WIKI_CRUMB))
                                        .border_b_1()
                                        .border_color(theme::border())
                                        .children(crumbs)
                                        // The kind tag sits at the right
                                        // edge: the crumb list starts at
                                        // a fixed x and never shifts as
                                        // you navigate.
                                        .child(div().flex_1())
                                        .child(kind_tag),
                                )
                            })
                            .child(div().flex_1().min_h_0().flex().child(detail_panel))
                            // The sibling popover anchors inside this
                            // column, under the crumb bar.
                            .when_some(popover, |d, p| d.child(p)),
                    ),
            );
        // The sibling popover rides an absolute overlay: surface_alt
        // fill + 1px border_strong (§2), listing the tier's siblings in
        // canonical order with the current entry marked.
        // The ruling form rides the sheet's scrim treatment. While it is
        // open the selection/clipboard macro is NOT attached: its
        // handlers mutate the wiki's own query strip, and FORM_CTX
        // rebinds those same actions for the form's field.
        if let Some(form) = self.ruling.clone() {
            base.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(theme::scrim())
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(56.))
                    .child(form),
            )
        } else {
            crate::field_key_actions!(base, cx, after_wiki_change)
        }
    }
}
/// The kind rail, its own cached entity: 13 buttons that repaint only
/// when the kind gate moves — search keystrokes and cursor moves leave
/// it frozen. Counts are static per corpus; the gate is pushed in by
/// `sync_rail`; clicks dispatch `RailPick` back to the wiki.
struct RailPanel {
    counts: Vec<(WikiKind, usize)>,
    /// Vault (campaign-layer) kinds with at least one note, in RAIL
    /// order — the VAULT section, so campaign notes never blur into
    /// the rules corpus.
    vault: Vec<(WikiKind, usize)>,
    selected: Vec<WikiKind>,
    /// Scroll viewport: 22 kinds no longer fit the pane. The handle
    /// lives here (the entity is cached) so the offset survives syncs.
    scroll: gpui::ScrollHandle,
    /// The gate as of the last render; a change is what triggers the
    /// scroll-to-active — a plain re-render must not fight the user's
    /// own wheeling.
    last_selected: Vec<WikiKind>,
    /// SAVED section: smart queries from queries.json.
    saved: Vec<SavedQuery>,
    saved_open: bool,
    /// Campaign name for the `VAULT: <CAMPAIGN>` header.
    vault_label: SharedString,
}

impl RailPanel {
    #[must_use]
    fn scroll_offset_y(&self) -> f32 {
        f32::from(self.scroll.offset().y)
    }
}

/// 11px/600 uppercase section header (design-language §3 type scale).
fn rail_header(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight(600.0))
        .text_color(theme::dim())
        .pt_1()
        .child(label.into())
}

impl Render for RailPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The gate moved: put the active kind on screen.
        if self.selected != self.last_selected {
            self.last_selected = self.selected.clone();
            if let [kind] = self.selected.as_slice() {
                // The flat child list is: SAVED header, saved rows (when
                // open), CORPUS header, corpus buttons, [VAULT header,
                // vault buttons]. Walk that layout to find the active
                // kind's slot.
                let saved_n = usize::from(self.saved_open) * self.saved.len();
                if let Some(pos) = self.counts.iter().position(|(k, _)| *k == *kind) {
                    self.scroll.scroll_to_item(2 + saved_n + pos);
                } else if let Some(pos) = self.vault.iter().position(|(k, _)| *k == *kind) {
                    self.scroll
                        .scroll_to_item(3 + saved_n + self.counts.len() + pos);
                }
            }
        }
        // SAVED: smart queries (collapsible).
        let mut saved_rows: Vec<_> = Vec::new();
        if self.saved_open {
            for (slot, q) in self.saved.iter().enumerate() {
                let name = q.name.clone();
                saved_rows.push(
                    div()
                        .id(("wiki-saved", slot))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .text_color(theme::subtext())
                        .truncate()
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(SavedPick { slot }), cx);
                        })
                        .child(name)
                        .into_any_element(),
                );
            }
        }
        // The section stacks vertically: the header is its own row
        // and the queries lay out beneath it like every other rail
        // row (the header div used to be a horizontal flex, which
        // drew the queries straight across beside it).
        let saved_header = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("wiki-saved-header")
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.saved_open = !this.saved_open;
                        cx.notify();
                    }))
                    .child(rail_header(format!(
                        "SAVED {} {}",
                        if self.saved_open { "▾" } else { "▸" },
                        self.saved.len()
                    ))),
            )
            .when(!self.saved.is_empty(), |d| d.children(saved_rows));
        // CORPUS: rules kinds (SRD + packs).
        let buttons: Vec<_> = self
            .counts
            .iter()
            .enumerate()
            .map(|(slot, (k, n))| {
                let kind = *k;
                let active = self.selected.as_slice() == [kind];
                div()
                    .id(("wiki-kind", slot))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(active, |d| d.bg(theme::active()))
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::muted()
                    })
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(RailPick { kind }), cx);
                    })
                    .child(format!("{} ({n})", k.label()))
            })
            .collect();
        // VAULT: campaign-note kinds, only when the campaign has any.
        let vault_rows: Vec<_> = self
            .vault
            .iter()
            .enumerate()
            .map(|(slot, (k, n))| {
                let kind = *k;
                let active = self.selected.as_slice() == [kind];
                div()
                    .id(("wiki-vault-kind", slot))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(!active, |d| d.hover(|dd| dd.bg(theme::surface_alt())))
                    .when(active, |d| d.bg(theme::active()))
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::muted()
                    })
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(RailPick { kind }), cx);
                    })
                    .child(format!("{} ({n})", k.label()))
            })
            .collect();
        div()
            .id("wiki-rail")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .child(saved_header)
            .child(rail_header("CORPUS"))
            .children(buttons)
            .when(!vault_rows.is_empty(), |d| {
                d.child(rail_header(format!(
                    "VAULT: {}",
                    self.vault_label.to_uppercase()
                )))
                .children(vault_rows)
            })
            .into_any()
    }
}

/// The facet chip panel, its own entity. Rebuilding ~50 chips costs
/// ~14ms per frame in debug; as a separate entity it only repaints
/// when `WikiView::refilter` sees the filter's chip-relevant half
/// actually change — search keystrokes and cursor moves skip it.
struct ChipPanel {
    /// Pushed in by `WikiView::sync_chips`: the visible groups, their
    /// values, and which are active. The panel reads no other entity at
    /// render time — gpui's reactive graph would otherwise dirty it on
    /// every keystroke and the whole split would be pointless.
    rows: Vec<(Group, Vec<SharedString>)>,
    active: Vec<(Group, SharedString)>,
}

impl ChipPanel {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            active: Vec::new(),
        }
    }
}

impl Render for ChipPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows: Vec<Div> = Vec::new();
        for (gi, (g, values)) in self.rows.iter().enumerate() {
            let mut chips: Vec<_> = Vec::new();
            for (ci, val) in values.iter().enumerate() {
                chips.push(WikiView::chip(
                    *g,
                    val.clone(),
                    self.active.contains(&(*g, val.clone())),
                    gi * 1_000 + ci,
                ));
            }
            if !chips.is_empty() {
                rows.push(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::muted())
                                .w(px(design::LABEL_COL))
                                .flex()
                                .justify_end()
                                .child(g.label()),
                        )
                        .child(div().flex().flex_wrap().gap_1().children(chips)),
                );
            }
        }
        div()
            .id("wiki-facets")
            .size_full()
            .flex()
            .flex_col()
            .gap_px()
            .bg(theme::surface())
            .p_2()
            .overflow_y_scroll()
            .children(rows)
            .into_any()
    }
}

/// The detail pane, its own cached entity. It is the wiki's heaviest
/// subtree (long text, progression tables, link chips) and it changes
/// only when the selection, hit list, pins, or sheet state move — so
/// `WikiView::sync_detail` pushes content in and the subtree stays
/// frozen through search keystrokes and list scrolling.
struct DetailPanel {
    detail: Option<Detail>,
    /// Compare mode (`v`): the pane swaps to a schema-aligned diff
    /// matrix across the pinned entries.
    compare: bool,
    diff_only: bool,
    compare_details: Vec<Detail>,
    /// Mirror of the view's subclass overlay (picker highlight).
    overlay: Option<String>,
    /// The lineage tree's viewport (dense tiers cap and scroll).
    tree_scroll: gpui::ScrollHandle,
    /// The tree slot the handle was last armed to; re-arming on every
    /// render would fight the user's own wheeling.
    tree_armed: Option<usize>,
}

impl DetailPanel {
    fn badge(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
        pill(text, color)
    }

    fn new() -> Self {
        Self {
            detail: None,
            compare: false,
            diff_only: false,
            compare_details: Vec::new(),
            overlay: None,
            tree_scroll: gpui::ScrollHandle::new(),
            tree_armed: None,
        }
    }

    fn link_chip(kind: WikiKind, index: String, name: String, slot: usize) -> Stateful<Div> {
        let idx = index;
        div()
            .id(("wiki-link", slot))
            .cursor_pointer()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(theme::surface())
            .hover(|d| d.bg(theme::active()))
            .text_color(theme::arcane())
            .on_click(move |_, window, cx| {
                window.dispatch_action(
                    Box::new(OpenLink {
                        kind,
                        index: idx.clone().into(),
                    }),
                    cx,
                );
            })
            .child(format!("{} · {}", kind.label(), name))
    }

    /// One inline run rendered with theme tokens (markdown tree).
    fn inline_span(run: &blackletter_types::wiki::markdown::Inline, slot: usize) -> AnyElement {
        // min_w_0: a flex item's default min-width is its content
        // width, so a long run would overflow the column (clipping
        // under the context rail) instead of wrapping its words.
        let mut d = div()
            .min_w_0()
            .text_color(theme::text())
            .child(run.text.clone());
        if run.bold {
            d = d.font_weight(gpui::FontWeight(600.0));
        }
        if run.italic {
            d = d.italic();
        }
        if run.code {
            d = d
                .font_family(crate::design::MONO)
                .text_xs()
                .bg(theme::tint(theme::border(), 0.35))
                .px_1()
                .rounded(gpui::px(4.));
        }
        match &run.wikilink {
            Some(target) => {
                let target = target.clone();
                d.id(("wiki-md-link", slot))
                    .cursor_pointer()
                    .text_color(theme::arcane())
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(CampaignLink {
                                target: target.clone().into(),
                            }),
                            cx,
                        );
                    })
                    .into_any_element()
            }
            None => d.into_any_element(),
        }
    }

    /// The markdown block tree for the prose column.
    fn md_blocks(blocks: &[blackletter_types::wiki::markdown::Block]) -> Vec<AnyElement> {
        use blackletter_types::wiki::markdown::Block;
        let mut out: Vec<AnyElement> = Vec::new();
        for (bi, b) in blocks.iter().enumerate() {
            let el = match b {
                Block::Heading { level, runs } => {
                    let size = match level {
                        1 => px(16.),
                        2 => px(14.),
                        _ => px(13.),
                    };
                    div()
                        .flex()
                        .flex_wrap()
                        .pt_1()
                        .text_size(size)
                        .font_weight(gpui::FontWeight(600.0))
                        .text_color(theme::text())
                        .children(
                            runs.iter()
                                .enumerate()
                                .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                        )
                        .into_any_element()
                }
                Block::Paragraph { runs } => div()
                    .flex()
                    .flex_wrap()
                    .text_size(px(13.))
                    .line_height(px(13. * 1.45))
                    .children(
                        runs.iter()
                            .enumerate()
                            .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                    )
                    .into_any_element(),
                Block::ListItem { ordered, runs } => div()
                    .flex()
                    .flex_wrap()
                    .pl_3()
                    .text_size(px(13.))
                    .child(div().text_color(theme::muted()).child(match ordered {
                        Some(n) => format!("{n}."),
                        None => "•".to_string(),
                    }))
                    .children(
                        runs.iter()
                            .enumerate()
                            .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                    )
                    .into_any_element(),
                Block::Quote { runs } => div()
                    .flex()
                    .flex_wrap()
                    .pl_2()
                    .border_l_2()
                    .border_color(theme::border_strong())
                    .text_size(px(13.))
                    .text_color(theme::subtext())
                    .children(
                        runs.iter()
                            .enumerate()
                            .map(|(si, r)| Self::inline_span(r, bi * 100 + si)),
                    )
                    .into_any_element(),
                Block::Code { lines } => div()
                    .font_family(crate::design::MONO)
                    .text_xs()
                    .text_color(theme::subtext())
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_md()
                    .p_2()
                    .children(lines.iter().map(|l| div().child(l.clone())))
                    .into_any_element(),
                Block::Table {
                    headers,
                    aligns,
                    rows,
                } => {
                    // Hairline-docked ledger table: header row in
                    // 600-weight subtext, body rows striped against
                    // surface_alt, hairline under every row. Cells
                    // flex_1 (min_w_0 so long cells wrap, never
                    // clip); alignment from the separator row.
                    let cell = |runs: &[blackletter_types::wiki::markdown::Inline],
                                align: blackletter_types::wiki::markdown::Align,
                                strong: bool,
                                slot: usize| {
                        let d = div().flex_1().min_w_0().flex().flex_wrap().text_xs();
                        let d = match align {
                            blackletter_types::wiki::markdown::Align::Right => d.justify_end(),
                            blackletter_types::wiki::markdown::Align::Center => d.justify_center(),
                            blackletter_types::wiki::markdown::Align::Left => d,
                        };
                        d.when(strong, |d| d.font_weight(gpui::FontWeight(600.0)))
                            .text_color(if strong {
                                theme::muted()
                            } else {
                                theme::text()
                            })
                            .children(
                                runs.iter()
                                    .enumerate()
                                    .map(|(ri, r)| Self::inline_span(r, slot * 100 + ri)),
                            )
                    };
                    let mut tbl = div()
                        .id(("wiki-md-table", bi))
                        .flex()
                        .flex_col()
                        .my_1()
                        .border_1()
                        .border_color(theme::border())
                        .rounded_md()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .bg(theme::surface())
                                .border_b_1()
                                .border_color(theme::border_strong())
                                .children(headers.iter().enumerate().map(|(ci, h)| {
                                    cell(h, aligns.get(ci).copied().unwrap_or_default(), true, ci)
                                })),
                        );
                    for (r, row) in rows.iter().enumerate() {
                        tbl = tbl.child(
                            div()
                                .flex()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .when(r % 2 == 1, |d| d.bg(theme::tint(theme::border(), 0.15)))
                                .when(r + 1 < rows.len(), |d| {
                                    d.border_b_1().border_color(theme::border())
                                })
                                .children(row.iter().enumerate().map(|(ci, c)| {
                                    cell(
                                        c,
                                        aligns.get(ci).copied().unwrap_or_default(),
                                        false,
                                        r * 10 + ci,
                                    )
                                })),
                        );
                    }
                    tbl.into_any_element()
                }
            };
            out.push(el);
        }
        out
    }

    /// The schema-aligned diff matrix (compare mode): one row per
    /// field, one column per pinned entry. Rows where every column
    /// agrees dim under `d`; divergent rows carry a 2px gold marker.
    fn matrix(&self) -> AnyElement {
        let ds = &self.compare_details;
        // Field order: identity first, then the schema-aligned stats
        // (union across columns, first-seen order), then sheet delta.
        let mut stat_keys: Vec<String> = Vec::new();
        for d in ds {
            for (k, _) in &d.stats {
                if !stat_keys.contains(k) {
                    stat_keys.push(k.clone());
                }
            }
        }
        let cols = ds.len();
        // Entry columns share the pane equally (flex_1 + min_w_0):
        // fixed 220px columns clipped long values with ellipses while
        // the right third of the pane sat empty.
        let header = div()
            .flex()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .w(px(110.))
                    .text_xs()
                    .text_color(theme::dim())
                    .child("attribute"),
            )
            .children(ds.iter().map(|d| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(gpui::FontWeight(600.0))
                    .child(d.name.clone())
            }));
        let mut rows: Vec<AnyElement> = Vec::new();
        let row = |label: &str, vals: Vec<String>, slot: usize, rows: &mut Vec<AnyElement>| {
            let all_same = vals.iter().all(|v| *v == vals[0]) && !vals.iter().any(|v| v.is_empty());
            let diverged = !all_same;
            let dim = self.diff_only && !diverged;
            let any_val = vals.iter().any(|v| !v.is_empty());
            if self.diff_only && !any_val {
                return;
            }
            rows.push(
                div()
                    .id(("wiki-mx", slot))
                    .flex()
                    .gap_2()
                    .px_2()
                    .py_0p5()
                    .border_b_1()
                    .border_color(theme::border())
                    .when(diverged, |d| d.border_l_2().border_color(theme::accent()))
                    .when(dim, |d| d.opacity(0.45))
                    .child(
                        div()
                            .w(px(110.))
                            .text_xs()
                            .text_color(theme::dim())
                            .child(label.to_string()),
                    )
                    .children(vals.into_iter().map(|v| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_family(crate::design::MONO)
                            .text_color(theme::text())
                            .child(v)
                    }))
                    .into_any_element(),
            );
        };
        row(
            "kind",
            ds.iter().map(|d| d.kind_label.to_string()).collect(),
            0,
            &mut rows,
        );
        row(
            "layer",
            ds.iter().map(|d| d.layer.to_string()).collect(),
            1,
            &mut rows,
        );
        for (ki, key) in stat_keys.iter().enumerate() {
            let vals: Vec<String> = ds
                .iter()
                .map(|d| {
                    d.stats
                        .iter()
                        .find(|(k, _)| k == key)
                        .map_or_else(|| "-".to_string(), |(_, v)| v.clone())
                })
                .collect();
            row(key, vals, 10 + ki, &mut rows);
        }
        // Description / effect: the prose body (wrapped), not the
        // clipped one-liner summary that repeats the rows above.
        // Rendered through the inline markdown parser so **bold**
        // subsection leads show as weight, not asterisks.
        {
            let bodies: Vec<String> = ds
                .iter()
                .map(|d| {
                    if d.paragraphs.is_empty() {
                        d.summary.clone()
                    } else {
                        d.paragraphs.join(" ")
                    }
                })
                .collect();
            let any_val = bodies.iter().any(|v| !v.is_empty());
            if !(self.diff_only && !any_val) {
                let all_same =
                    bodies.iter().all(|v| *v == bodies[0]) && !bodies.iter().any(|v| v.is_empty());
                let diverged = !all_same;
                let dim = self.diff_only && !diverged;
                rows.push(
                    div()
                        .id(("wiki-mx", 900usize))
                        .flex()
                        .gap_2()
                        .px_2()
                        .py_0p5()
                        .border_b_1()
                        .border_color(theme::border())
                        .when(diverged, |d| d.border_l_2().border_color(theme::accent()))
                        .when(dim, |d| d.opacity(0.45))
                        .child(
                            div()
                                .w(px(110.))
                                .text_xs()
                                .text_color(theme::dim())
                                .child("description"),
                        )
                        .children(bodies.into_iter().map(|v| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::text())
                                .children(
                                    blackletter_types::wiki::markdown::inline(&v)
                                        .into_iter()
                                        .map(|run| {
                                            div()
                                                .when(run.bold, |d| {
                                                    d.font_weight(gpui::FontWeight(600.0))
                                                })
                                                .when(run.italic, |d| d.italic())
                                                .child(run.text)
                                        }),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
        // Sheet delta: what adding each entry would do to the open
        // character (only when a sheet is loaded).
        if ds.iter().any(|d| d.on_sheet.is_some()) {
            row(
                "sheet delta",
                ds.iter()
                    .map(|d| {
                        if d.delta.is_empty() {
                            String::new()
                        } else {
                            d.delta.join("; ")
                        }
                    })
                    .collect(),
                901,
                &mut rows,
            );
        }
        div()
            .size_full()
            .id("wiki-matrix")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight(600.0))
                            .child(format!("compare · {cols} entries")),
                    )
                    .child(
                        div()
                            .id("wiki-diff-only")
                            .cursor_pointer()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .when(self.diff_only, |d| d.bg(theme::active()))
                            .border_1()
                            .border_color(theme::border_strong())
                            .text_xs()
                            .text_color(theme::subtext())
                            .child("Diff only [d]")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(WikiDiffOnly), cx)
                            }),
                    ),
            )
            .child(header)
            .children(rows)
            .into_any_element()
    }
}

impl Render for DetailPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Compare mode swaps the whole pane into the matrix.
        if self.compare && self.compare_details.len() >= 2 {
            return div()
                .id("wiki-detail")
                .size_full()
                .child(self.matrix())
                .into_any();
        }
        div()
            .id("wiki-detail")
            .size_full()
            .flex()
            .child(
                // ---- main reading column ----
                {
                    let mut col = div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .id("wiki-detail-col")
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2();
                    if let Some(d) = self.detail.as_ref() {
                        let back_n = !d.back.is_empty();
                        let back_chips: Vec<_> = d
                            .back
                            .iter()
                            .enumerate()
                            .map(|(slot, (k, idx, name))| {
                                Self::link_chip(*k, idx.clone(), name.clone(), 1_000 + slot)
                            })
                            .collect();
                        col = col
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_baseline()
                                    .child(
                                        div()
                                            .text_size(px(18.))
                                            .font_weight(gpui::FontWeight(600.0))
                                            .child(d.name.clone()),
                                    )
                                    .child(Self::badge(
                                        match d.layer {
                                            "SRD" => "SRD 2014",
                                            other => other,
                                        },
                                        match d.layer {
                                            "SRD" => theme::arcane(),
                                            "pack" => theme::good(),
                                            _ => theme::warn(),
                                        },
                                    ))
                                    .when_some(d.on_sheet, |dd, owned| {
                                        dd.child(Self::badge(
                                            if owned { "owned" } else { "not owned" },
                                            if owned { theme::good() } else { theme::muted() },
                                        ))
                                    })
                                    .when_some(d.save.clone(), |dd, s| {
                                        dd.child(Self::badge(format!("{s} save"), theme::arcane()))
                                    })
                                    .when(d.conc, |dd| dd.child(Self::badge("conc", theme::warn())))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::faint())
                                            .child(d.kind_label.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::muted())
                                    .child(d.summary.clone()),
                            );
                        // Tabular stat ledger: 4-column key/value strip with
                        // hairline dividers, mono values (never a run-on
                        // metadata sentence).
                        if !d.stats.is_empty() {
                            // Pad every row to 4 cells so the columns line
                            // up across rows (a short last row keeps the
                            // same column grid, empty cells included).
                            let cells: Vec<_> = d
                                .stats
                                .chunks(4)
                                .map(|chunk| {
                                    let mut row = div()
                                        .flex()
                                        .gap_2()
                                        .py_0p5()
                                        .border_b_1()
                                        .border_color(theme::border());
                                    for i in 0..4 {
                                        let cell = chunk.get(i).cloned();
                                        row = row.child(
                                            div().flex_1().min_w_0().flex().gap_1().when_some(
                                                cell,
                                                |dd, (k, v)| {
                                                    dd.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme::dim())
                                                            .child(k),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(crate::design::MONO)
                                                            .text_color(theme::text())
                                                            .truncate()
                                                            .child(v),
                                                    )
                                                },
                                            ),
                                        );
                                    }
                                    row
                                })
                                .collect();
                            col = col.child(div().flex().flex_col().children(cells));
                        }
                        // House-rule inset box: 2px left bar, citation stays
                        // clickable through OpenLink (campaign note rows).
                        if !d.house_rules.is_empty() {
                            col = col.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .pl_2()
                                    .py_1()
                                    .border_l_2()
                                    .border_color(theme::warn())
                                    .bg(theme::tint(theme::warn(), 0.06))
                                    .child(Self::badge("HOUSE RULE", theme::warn()))
                                    .children(d.house_rules.iter().map(
                                        |(field, value, source)| {
                                            div()
                                                .text_xs()
                                                .text_color(theme::subtext())
                                                .child(format!("{field} = {value}  —  {source}"))
                                        },
                                    )),
                            );
                        }
                        // Prose & rulings: campaign notes render their span
                        // lines (clickable wikilinks); SRD/pack prose flows
                        // through the markdown block tree.
                        if d.blocks.is_empty() && !d.campaign_body.is_empty() {
                            col = col.children(d.campaign_body.iter().enumerate().map(
                                |(li, spans)| {
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .text_size(px(13.))
                                        .line_height(px(13. * 1.45))
                                        .children(spans.iter().enumerate().map(|(si, s)| {
                                            match &s.link {
                                                Some(target) => {
                                                    let target = target.clone();
                                                    div()
                                                        .id(("wiki-body-link", li * 1_000 + si))
                                                        .cursor_pointer()
                                                        .text_color(theme::arcane())
                                                        .child(s.text.clone())
                                                        .on_click(move |_, window, cx| {
                                                            window.dispatch_action(
                                                                Box::new(CampaignLink {
                                                                    target: target.clone().into(),
                                                                }),
                                                                cx,
                                                            );
                                                        })
                                                        .into_any_element()
                                                }
                                                None => div()
                                                    .text_color(theme::text())
                                                    .child(s.text.clone())
                                                    .into_any_element(),
                                            }
                                        }))
                                },
                            ));
                        } else {
                            col = col.children(Self::md_blocks(&d.blocks));
                        }
                        // Class/subclass 1-20 progression ledger: fixed
                        // columns (LV 28px right-mono, PB 36px, FEATURES
                        // flex, then one 28px mono slot column per spell
                        // level the class actually uses). Hairline above
                        // the tier breaks (5/11/17), alternating row
                        // tints, gold bar on the open sheet's level, and
                        // feature names as links.
                        if !d.progression.is_empty() {
                            // Which slot columns does this class use?
                            let used: Vec<usize> = (0..9)
                                .filter(|i| d.progression.iter().any(|r| r.slots[*i] > 0))
                                .collect();
                            let ordinal = |i: usize| -> String {
                                match i + 1 {
                                    1 => "1st".into(),
                                    2 => "2nd".into(),
                                    3 => "3rd".into(),
                                    n => format!("{n}th"),
                                }
                            };
                            // Subclass overlay picker (class pages with
                            // subclasses): clicking one re-renders the
                            // ledger with that subclass's real features at
                            // 3/7/15/20.
                            if !d.subclasses.is_empty() {
                                let mut picker = div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .items_center()
                                    .pt_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::dim())
                                            .child("subclass overlay"),
                                    );
                                for (si, (idx, name)) in d.subclasses.iter().enumerate() {
                                    let idx = idx.clone();
                                    let on = self.overlay.as_deref() == Some(idx.as_str());
                                    picker = picker.child(
                                        div()
                                            .id(("wiki-overlay", si))
                                            .cursor_pointer()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .text_xs()
                                            .when(!on, |dd| dd.hover(|d| d.bg(theme::surface())))
                                            .when(on, |dd| dd.bg(theme::active()))
                                            .text_color(if on {
                                                theme::text()
                                            } else {
                                                theme::arcane()
                                            })
                                            .child(name.clone())
                                            .on_click(move |_, window, cx| {
                                                window.dispatch_action(
                                                    Box::new(OverlayPick(Some(idx.clone()))),
                                                    cx,
                                                );
                                            }),
                                    );
                                }
                                col = col.child(picker);
                            }
                            // Header row.
                            let mut head = div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .border_b_1()
                                .border_color(theme::border_strong())
                                .text_xs()
                                .text_color(theme::dim())
                                .child(div().w(px(28.)).justify_end().flex().child("LV"))
                                .child(div().w(px(40.)).child("PB"))
                                .child(div().flex_1().min_w_0().child("FEATURES"));
                            for i in &used {
                                head = head.child(div().w(px(32.)).flex().justify_end().child(
                                    if d.pact {
                                        "Slots".to_string()
                                    } else {
                                        ordinal(*i)
                                    },
                                ));
                            }
                            col = col.child(head);
                            for (pi, p) in d.progression.iter().enumerate() {
                                let tier_break = matches!(p.level, 5 | 11 | 17);
                                let sheet_here = d.sheet_level == p.level;
                                let mut row = div()
                                    // text_sm at the row: the numbers
                                    // inherited the 16px default while
                                    // features were 12px text_xs — meet
                                    // in the middle at 14px for every
                                    // cell.
                                    .text_sm()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .when(pi % 2 == 1, |dd| {
                                        dd.bg(theme::tint(theme::border(), 0.15))
                                    })
                                    .when(tier_break, |dd| {
                                        dd.border_t_1().border_color(theme::border())
                                    })
                                    .when(sheet_here, |dd| {
                                        dd.border_l_2()
                                            .border_b_2()
                                            .border_color(theme::accent())
                                            .bg(theme::tint(theme::accent(), 0.06))
                                    })
                                    .child(
                                        div()
                                            .w(px(28.))
                                            .flex()
                                            .justify_end()
                                            .font_family(crate::design::MONO)
                                            .text_color(theme::subtext())
                                            .child(p.level.to_string()),
                                    )
                                    .child(
                                        div()
                                            .w(px(40.))
                                            .font_family(crate::design::MONO)
                                            .text_color(theme::subtext())
                                            .child(format!("+{}", p.prof)),
                                    );
                                // Features: each name a link when it
                                // resolves; overlay-sourced features tint
                                // arcane so the subclass kit reads apart.
                                let mut feats =
                                    div().flex_1().min_w_0().flex().flex_wrap().gap_x_1();
                                for (fi, (name, target, from_sub)) in p.features.iter().enumerate()
                                {
                                    if let Some((k, idx)) = target {
                                        let (k, idx) = (*k, idx.clone());
                                        feats = feats.child(
                                            div()
                                                .id(("wiki-prog-feat", pi * 10 + fi))
                                                .cursor_pointer()
                                                .text_xs()
                                                .hover(|d| d.text_color(theme::accent_hover()))
                                                .text_color(if *from_sub {
                                                    theme::arcane()
                                                } else {
                                                    theme::text()
                                                })
                                                .child(name.clone())
                                                .on_click(move |_, window, cx| {
                                                    window.dispatch_action(
                                                        Box::new(OpenLink {
                                                            kind: k,
                                                            index: idx.clone().into(),
                                                        }),
                                                        cx,
                                                    );
                                                }),
                                        );
                                    } else {
                                        feats = feats.child(
                                            div()
                                                .text_xs()
                                                .text_color(if *from_sub {
                                                    theme::arcane()
                                                } else {
                                                    theme::subtext()
                                                })
                                                .child(name.clone()),
                                        );
                                    }
                                    if fi + 1 < p.features.len() {
                                        feats = feats.child(
                                            div().text_xs().text_color(theme::faint()).child(","),
                                        );
                                    }
                                }
                                row = row.child(feats);
                                for i in &used {
                                    let n = p.slots[*i];
                                    // Pact magic: only the active column
                                    // carries a number; label it with the
                                    // slot level for clarity.
                                    let show = if n > 0 {
                                        n.to_string()
                                    } else {
                                        "—".to_string()
                                    };
                                    row = row.child(
                                        div()
                                            .w(px(32.))
                                            .flex()
                                            .justify_end()
                                            .font_family(crate::design::MONO)
                                            .text_color(if n > 0 {
                                                theme::text()
                                            } else {
                                                theme::faint()
                                            })
                                            .child(show),
                                    );
                                }
                                col = col.child(row);
                            }
                        }
                        // Forward links live in the rail's numbered LINKS
                        // list only (no duplicate chip wall here); the main
                        // column keeps backlinks, which the rail omits —
                        // except on class pages, where 60+ backlink chips
                        // are noise: two pivot buttons jump to the class's
                        // spell list and feature set instead.
                        if !d.pivots.is_empty() {
                            let mut piv =
                                div().flex().flex_wrap().gap_1().pt_2().child(
                                    div().text_xs().text_color(theme::dim()).child("backlinks"),
                                );
                            for (pi, (label, query, _n)) in d.pivots.iter().enumerate() {
                                let q = SharedString::from(query.clone());
                                piv = piv.child(
                                    div()
                                        .id(("wiki-pivot", pi))
                                        .cursor_pointer()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .text_xs()
                                        .text_color(theme::text())
                                        .hover(|dd| dd.bg(theme::active()))
                                        .child(label.clone())
                                        .on_click(move |_, window, cx| {
                                            window.dispatch_action(
                                                Box::new(PivotQuery(q.clone())),
                                                cx,
                                            );
                                        }),
                                );
                            }
                            col = col.child(piv);
                        } else {
                            col = col.when(back_n, |dd| {
                                dd.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::dim())
                                        .child("linked from"),
                                )
                                .child(div().flex().flex_wrap().gap_1().children(back_chips))
                            });
                        }
                    } else {
                        col = col.child(
                            div()
                                .text_sm()
                                .text_color(theme::muted())
                                .child("Pick a row to see the entry"),
                        );
                    }
                    col
                },
            )
            .child(div().w(px(1.)).bg(theme::border()))
            // ---- context sub-rail (240px): lineage tree, sheet delta +
            // primary/secondary buttons, numbered links. ----
            .child({
                let mut rail = div()
                    .w(px(design::WIKI_CTX_RAIL))
                    .min_h_0()
                    .id("wiki-ctx-rail")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .bg(theme::surface());
                if let Some(d) = self.detail.as_ref() {
                    // Lineage & siblings tree: the innermost tier's
                    // siblings as an indented outline, current entry
                    // gold-barred. One click bounces across a kit.
                    if !d.tree.is_empty() {
                        let tier_label = d
                            .lineage
                            .iter()
                            .rev()
                            .find(|s| !s.siblings.is_empty())
                            .map(|s| s.label.clone())
                            .unwrap_or_default();
                        // Dense tiers (a Lv 2 Evocation school lists
                        // ~15 siblings) must not push SHEET and LINKS
                        // off-screen: the tree caps at ~8 rows and
                        // scrolls, armed to the current entry.
                        let mut tree = div()
                            .id("wiki-tree-scroll")
                            .track_scroll(&self.tree_scroll)
                            .max_h(px(8. * 22.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(theme::dim())
                                    .child(tier_label),
                            );
                        for (slot, (kind, index, name)) in d.tree.iter().enumerate() {
                            let (kind, index) = (*kind, index.clone());
                            let current = d.self_ref == (kind, index.clone());
                            if current && self.tree_armed != Some(slot) {
                                self.tree_armed = Some(slot);
                                self.tree_scroll.scroll_to_item(slot + 1); // +1: tier label leads
                            }
                            tree = tree.child(
                                div()
                                    .id(("wiki-tree", slot))
                                    // flex_none: inside the capped
                                    // scroll column, flex children
                                    // would shrink to fit and crush
                                    // every row to ~1px; keep natural
                                    // height and let the column scroll.
                                    .flex_none()
                                    .cursor_pointer()
                                    .pl_2()
                                    .py_0p5()
                                    .text_xs()
                                    .when(current, |dd| {
                                        dd.border_l_2().border_color(theme::accent())
                                    })
                                    .text_color(if current {
                                        theme::text()
                                    } else {
                                        theme::subtext()
                                    })
                                    .truncate()
                                    .on_click(move |_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(OpenLink {
                                                kind,
                                                index: index.clone().into(),
                                            }),
                                            cx,
                                        );
                                    })
                                    .child(name.clone()),
                            );
                        }
                        rail = rail
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight(600.0))
                                    .text_color(theme::dim())
                                    .child("LINEAGE"),
                            )
                            .child(tree);
                    }
                    // Sheet delta preview + the pane's two buttons.
                    rail = rail
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight(600.0))
                                .text_color(theme::dim())
                                .child("SHEET"),
                        )
                        .when(!d.delta.is_empty(), |dd| {
                            dd.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::dim())
                                    .child("if added (preview, nothing changes)"),
                            )
                            .children(d.delta.iter().map(|l| {
                                div()
                                    .text_xs()
                                    .font_family(crate::design::MONO)
                                    .text_color(if l.starts_with('+') {
                                        theme::good()
                                    } else if l.starts_with('-') {
                                        theme::danger()
                                    } else {
                                        theme::subtext()
                                    })
                                    .child(l.clone())
                            }))
                        })
                        .when(d.addable, |dd| {
                            dd.child(
                                div()
                                    .id("wiki-add")
                                    .cursor_pointer()
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(theme::accent())
                                    .text_xs()
                                    .text_color(theme::accent_text())
                                    .child("Add to Sheet [F2]")
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(WikiAdd), cx)
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("wiki-pin-add")
                                .cursor_pointer()
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(theme::border_strong())
                                .text_xs()
                                .text_color(theme::subtext())
                                .child(if d.pinned { "Unpin [p]" } else { "Pin [p]" })
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(WikiPin), cx)
                                }),
                        );
                    // Links & backlinks, numbered 1-9 (shift-1..9 follows
                    // them; the tray says so).
                    let numbered: Vec<_> = d
                        .links
                        .iter()
                        .take(9)
                        .enumerate()
                        .map(|(slot, (k, idx, name))| {
                            let (kind, index) = (*k, idx.clone());
                            div()
                                .id(("wiki-rail-link", slot))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(theme::arcane())
                                .truncate()
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(OpenLink {
                                            kind,
                                            index: index.clone().into(),
                                        }),
                                        cx,
                                    );
                                })
                                .child(format!("{} · {}", slot + 1, name))
                        })
                        .collect();
                    let cites: Vec<_> = d
                        .citations
                        .iter()
                        .enumerate()
                        .map(|(slot, (k, path))| {
                            let (kind, path) = (*k, path.clone());
                            let label = format!("mentioned in: {path}");
                            div()
                                .id(("wiki-rail-cite", slot))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(theme::arcane())
                                .truncate()
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(OpenLink {
                                            kind,
                                            index: path.clone().into(),
                                        }),
                                        cx,
                                    );
                                })
                                .child(label)
                        })
                        .collect();
                    rail = rail
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight(600.0))
                                .text_color(theme::dim())
                                .child("LINKS"),
                        )
                        .children(numbered)
                        .children(cites);
                }
                rail
            })
            .into_any()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_types::database::reference::Edition;
    use gpui::TestAppContext;

    fn corpus() -> Arc<Corpus> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
    }

    #[gpui::test]
    fn spell_detail_carries_save_and_conc(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        view.update(cx, |v, _window, cx| {
            let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
            v.sel = v.hits.iter().position(|&i| i == fb).unwrap();
            let d = v.selected_detail(cx).unwrap();
            assert_eq!(d.save.as_deref(), Some("Dex"), "fireball: Dex save");
            assert!(!d.conc, "fireball: no concentration");
            let hp = v.index.find(WikiKind::Spell, "hold-person").unwrap();
            v.sel = v.hits.iter().position(|&i| i == hp).unwrap();
            let d = v.selected_detail(cx).unwrap();
            assert_eq!(d.save.as_deref(), Some("Wis"), "hold person: Wis save");
            assert!(d.conc, "hold person: concentration");
        })
        .ok();
    }

    #[gpui::test]
    fn detail_badges_house_rules_with_citation(cx: &mut TestAppContext) {
        let corpus = {
            let mut c = (*corpus()).clone();
            let ov: blackletter_types::overrides::Overrides = serde_json::from_str(
                r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"Endara GM ruling"}]"#,
            )
            .unwrap();
            ov.apply(&mut c).unwrap();
            Arc::new(c)
        };
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus, library, None, None, None, cx)
        });
        view.update(cx, |v, _window, cx| {
            let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
            v.sel = v.hits.iter().position(|&i| i == fb).unwrap();
            let d = v.selected_detail(cx).unwrap();
            assert_eq!(
                d.house_rules,
                vec![(
                    "level".to_string(),
                    "4".to_string(),
                    "Endara GM ruling".to_string()
                )]
            );
            // Untouched rows carry no badge data.
            let hp = v.index.find(WikiKind::Spell, "hold-person").unwrap();
            v.sel = v.hits.iter().position(|&i| i == hp).unwrap();
            let d = v.selected_detail(cx).unwrap();
            assert!(d.house_rules.is_empty());
        })
        .ok();
    }

    #[gpui::test]
    fn search_ranks_and_links_jump(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        let _ = view.update(cx, |v, _window, cx| {
            // Default gate: spells only.
            assert!(v.hits.len() > 300);
            assert!(
                v.hits
                    .iter()
                    .all(|&i| v.index.row(i).id.kind == WikiKind::Spell)
            );
            // Text filter finds fireball and ranks it early.
            v.field.insert("fire ball");
            after_wiki_change(v, cx);
            let fb = v.index.find(WikiKind::Spell, "fireball").unwrap();
            let pos = v.hits.iter().position(|&i| i == fb).expect("fireball hits");
            assert!(pos < 5, "fireball ranked {pos}");
            // Detail carries the wizard link; clicking it lands on the class.
            v.sel = pos;
            let d = v.selected_detail(cx).unwrap();
            let wiz = d
                .links
                .iter()
                .find(|(k, _, n)| *k == WikiKind::Class && n == "Wizard")
                .expect("fireball links to wizard");
            v.jump(&(wiz.0, wiz.1.clone()), cx);
            assert_eq!(v.index.row(v.hits[v.sel]).id.kind, WikiKind::Class);
        });
    }

    #[gpui::test]
    fn backspace_and_friends_edit_the_search_field(cx: &mut TestAppContext) {
        cx.update(|cx| cx.bind_keys(wiki_keys()));
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        view.update(cx, |v, window, cx| {
            v.insert = true;
            window.focus(&v.focus_handle, cx);
        })
        .unwrap();
        let _ = view.update(cx, |v, _window, cx| {
            v.field.insert("fire ball");
            after_wiki_change(v, cx);
            assert!(!v.hits.is_empty());
        });
        cx.simulate_keystrokes(view.into(), "ctrl-backspace");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| assert_eq!(v.field.text(), "fire "));
        cx.simulate_keystrokes(view.into(), "backspace");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| assert_eq!(v.field.text(), "fire"));
        cx.simulate_keystrokes(view.into(), "escape");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| {
            assert_eq!(v.field.text(), "fire", "esc leaves insert, keeps text");
            assert!(!v.insert, "esc drops to normal");
        });
    }

    #[gpui::test]
    fn jump_list_resumes_the_overlay_and_walks_back(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, cx| {
            // Open the paladin class, pick an overlay, then click a
            // ledger feature (jump to the feature row).
            assert!(v.open_by_name(Some(WikiKind::Class), "paladin", cx));
            v.on_overlay_pick(
                &OverlayPick(Some("oath-of-devotion".to_string())),
                _window,
                cx,
            );
            assert!(v.open_by_name(Some(WikiKind::Feature), "lay-on-hands", cx));
            // ctrl-o: back to the paladin WITH the overlay restored —
            // the exact thing the user was looking at.
            v.history_step(-1, _window, cx);
            assert_eq!(
                v.selected_entry(),
                Some((WikiKind::Class, "paladin".to_string()))
            );
            assert_eq!(
                v.overlay.as_deref(),
                Some("oath-of-devotion"),
                "back resumes the subclass preview"
            );
            // ctrl-i: forward to the feature again.
            v.history_step(1, _window, cx);
            assert_eq!(
                v.selected_entry(),
                Some((WikiKind::Feature, "lay-on-hands".to_string()))
            );
            // The list round-trips through the session shape.
            let marks = v.jump_marks_for_session();
            v.load_jumps(&marks);
            assert_eq!(v.history, marks_to_marks(&marks));
        });
    }

    fn marks_to_marks(marks: &[(String, String)]) -> Vec<JumpMark> {
        marks
            .iter()
            .map(|(k, idx)| {
                if k.is_empty() {
                    JumpMark::Sheet
                } else {
                    JumpMark::Entry {
                        target: (WikiKind::from_key(k).expect("kind"), idx.clone()),
                        overlay: None,
                    }
                }
            })
            .collect()
    }

    #[gpui::test]
    fn row_clicks_push_marks_and_dedup(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        let _ = view.update(cx, |v, window, cx| {
            // The RowSelected handler's logic (the action dispatch
            // itself needs focus plumbing headless tests don't have):
            // select row 1 and push, as the click handler does.
            let first = v.selected_entry();
            // The entry the user was on before clicking (e.g. reached
            // via a link) is already a mark.
            if let Some((k, idx)) = &first {
                v.push_jump_mark(&(*k, idx.clone()));
            }
            v.sel = 1;
            let target = {
                let row = v.index.row(v.hits[1]);
                (row.id.kind, row.id.index.clone())
            };
            v.push_jump_mark(&target);
            let second = v.selected_entry();
            assert_ne!(first, second, "the click moved the selection");
            // Repeat click: dedup collapses it.
            v.push_jump_mark(&target);
            assert_eq!(v.history.len(), 2, "repeat click does not double-record");
            // ctrl-o walks back through the clicked entries.
            v.history_step(-1, window, cx);
            assert_eq!(v.selected_entry(), first, "ctrl-o returns to row 0");
        });
    }

    #[gpui::test]
    fn pin_jump_leaves_the_rail_working(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, cx| {
            // Pin the selected spell, then jump via the pin chip's path.
            let target = {
                let row = v.index.row(v.hits[v.sel]);
                (row.id.kind, row.id.index.clone())
            };
            v.pin_selected(cx);
            v.jump(&target, cx);
            assert!(v.pinned.contains(&target));
            // The rail must still work: gate to Class, then back off.
            v.select_kind(WikiKind::Class, cx);
            assert!(
                v.hits
                    .iter()
                    .all(|&h| v.index.row(h).id.kind == WikiKind::Class)
            );
            assert!(!v.hits.is_empty());
            // The query strip must re-print too: a jump synced it once,
            // and a stale strip would silently clobber the filter on
            // next edit. (The strip IS the DSL mirror now.)
            let bar = v.field.text().to_string();
            assert!(
                bar.contains("class"),
                "rail click re-prints the strip: {bar}"
            );
            v.select_kind(WikiKind::Class, cx);
            assert!(v.hits.len() > 300, "gate cleared back to all spells");
        });
    }

    #[gpui::test]
    #[ignore]
    fn bench_render_frames(cx: &mut TestAppContext) {
        use std::time::Instant;
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        let t = Instant::now();
        for _ in 0..50 {
            view.update(cx, |v, window, cx| {
                let _ = v.render(window, cx);
            })
            .unwrap();
        }
        eprintln!("render x50 (element build only): {:?}", t.elapsed());
        // With a search narrowing + detail pane open.
        let _ = view.update(cx, |v, _w, cx| {
            v.field.insert("fireball");
            after_wiki_change(v, cx);
        });
        cx.run_until_parked();
        let t = Instant::now();
        for _ in 0..50 {
            view.update(cx, |v, window, cx| {
                let _ = v.render(window, cx);
            })
            .unwrap();
        }
        eprintln!("render x50 (detail open): {:?}", t.elapsed());
        // Full frames (layout + paint) via the test compositor.
        view.update(cx, |v, window, cx| {
            v.insert = true;
            window.focus(&v.focus_handle, cx);
        })
        .unwrap();
        cx.run_until_parked();
        for label in ["idle", "keystroke"] {
            let t = Instant::now();
            for _ in 0..10 {
                if label == "keystroke" {
                    cx.simulate_keystrokes(view.into(), "backspace");
                } else {
                    view.update(cx, |_v, _w, cx| cx.notify()).unwrap();
                }
                cx.run_until_parked();
            }
            eprintln!("full frame {label} x10: {:?}", t.elapsed());
        }
        // The real pain: typing a query one char at a time.
        let _ = view.update(cx, |v, _w, _cx| {
            v.field_mut().select_all();
            v.field_mut().delete_selection();
            after_wiki_change(v, _cx);
        });
        cx.run_until_parked();
        let t = Instant::now();
        for ch in "fireball".chars() {
            cx.simulate_keystrokes(view.into(), ch.to_string().as_str());
            cx.run_until_parked();
        }
        eprintln!("type 'fireball' (8 frames): {:?}", t.elapsed());
        // Bisect the idle frame: bare rail gate, empty list, no detail.
        let _ = view.update(cx, |v, _w, cx| {
            v.filter.kinds = vec![WikiKind::RuleSection];
            v.filter.text = vec!["zzzzz".into()];
            v.refilter(cx);
        });
        cx.run_until_parked();
        let t = Instant::now();
        for _ in 0..10 {
            view.update(cx, |_v, _w, cx| cx.notify()).unwrap();
            cx.run_until_parked();
        }
        eprintln!("idle frame, empty list+no detail x10: {:?}", t.elapsed());
        // Chips-heavy gate: spells (many facet groups) but list emptied.
        let _ = view.update(cx, |v, _w, cx| {
            v.filter.kinds = vec![WikiKind::Spell];
            v.filter.text = vec!["zzzzz".into()];
            v.refilter(cx);
        });
        cx.run_until_parked();
        let t = Instant::now();
        for _ in 0..10 {
            view.update(cx, |_v, _w, cx| cx.notify()).unwrap();
            cx.run_until_parked();
        }
        eprintln!(
            "idle frame, spell chips + empty list x10: {:?}",
            t.elapsed()
        );
        // Headless breakdown of the typing path: filter scan vs detail
        // build (no character here, so no add-preview delta).
        let _ = view.update(cx, |v, _w, cx| {
            let t = Instant::now();
            for _ in 0..200 {
                let hits = apply_owned(&v.index, &v.filter, None);
                std::hint::black_box(hits.len());
            }
            eprintln!("apply_owned x200 (spell gate): {:?}", t.elapsed());
            let t = Instant::now();
            for _ in 0..200 {
                let d = v.selected_detail(cx);
                std::hint::black_box(d.map(|d| d.paragraphs.len()));
            }
            eprintln!("selected_detail x200 (no char): {:?}", t.elapsed());
        });
    }

    #[gpui::test]
    fn vim_mode_j_k_scroll_and_tab_hops_bars(cx: &mut TestAppContext) {
        cx.update(|cx| cx.bind_keys(wiki_keys()));
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        // Normal mode: j/k scroll the list.
        let _ = view.update(cx, |v, window, cx| window.focus(&v.focus_handle, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "j j");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| assert_eq!(v.sel, 2));
        // i: insert mode — j becomes a letter again.
        cx.simulate_keystrokes(view.into(), "i");
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "f i r e");
        cx.run_until_parked();
        let _ = view.update(cx, |v, window, _cx| {
            assert_eq!(v.field.text(), "fire");
            assert!(v.focus_handle.is_focused(window));
            // Typing refilters (sel resets to 0); a typed `i` must not
            // have fired the normal-mode chord.
            assert_eq!(v.sel, 0, "typing refilters, it does not chord");
        });
        // The unified strip: typing goes to the one field; esc leaves
        // insert mode with the text intact, and i returns to the strip.
        cx.simulate_keystrokes(view.into(), "escape i");
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "space b a l l");
        cx.run_until_parked();
        let _ = view.update(cx, |v, window, _cx| {
            assert_eq!(v.field.text(), "fire ball", "the strip keeps its text");
            assert!(v.focus_handle.is_focused(window), "i finds the strip");
        });
        // esc: back to normal — j scrolls again, text survives.
        cx.simulate_keystrokes(view.into(), "escape");
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "j");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| {
            assert_eq!(v.field.text(), "fire ball", "esc preserves the text");
            assert!(!v.insert);
            assert!(v.sel >= 1, "j scrolls the fire-ball hits");
        });
        // esc out, p pins the selected entry.
        cx.simulate_keystrokes(view.into(), "escape p");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| {
            assert!(!v.pinned.is_empty(), "p pins the selection");
        });
    }

    #[gpui::test]
    fn sheet_lens_chip_toggles_the_lens_and_the_mirror(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        view.update(cx, |v, window, cx| {
            let _ = v.render(window, cx); // builds the DSL bar
            // The lens chips only exist with a sheet in hand.
            assert!(!v.visible_groups(false).contains(&Group::Sheet));
            assert!(v.visible_groups(true).contains(&Group::Sheet));
            v.toggle(Group::Sheet, "owned", cx);
            assert_eq!(v.filter.lens, Some(Lens::Owned));
            assert!(v.hits.is_empty(), "lens with no sheet matches nothing");
            assert!(
                v.field.text().contains("owned:yes"),
                "the strip mirrors the lens"
            );
            v.toggle(Group::Sheet, "owned", cx);
            assert_eq!(v.filter.lens, None);
            v.toggle(Group::Sheet, "eligible", cx);
            assert_eq!(v.filter.lens, Some(Lens::Eligible));
            v.toggle(Group::Sheet, "owned", cx);
            assert_eq!(v.filter.lens, Some(Lens::Owned), "one lens at a time");
        })
        .unwrap();
    }

    #[gpui::test]
    fn note_sheet_lights_the_lens_row_and_owned_hits(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        view.update(cx, |v, window, cx| {
            let _ = v.render(window, cx); // builds the chip panel, as live
            // The root pushes the open sheet's character; that alone
            // must light the sheet chip row and feed the lens hits.
            let mut c = blackletter_types::sheet::Character::default();
            c.inventory
                .0
                .insert("Bag of Holding".into(), Default::default());
            v.note_sheet(Some(c), cx);
            assert!(v.has_sheet, "the push records the sheet");
            // The lens lives in the query strip's pills only: the
            // drawer never repeats the sheet row (one control per
            // filter), but the lens state must still be settable.
            let panel = v.chips.clone().expect("chips built by first render");
            let has_row = panel.read(cx).rows.iter().any(|(g, _)| *g == Group::Sheet);
            assert!(!has_row, "the drawer never carries the sheet row");
            // The DSL path leaves kinds empty (no kind: token); the
            // lens must survive that gate too.
            v.filter.kinds = Vec::new();
            v.refilter(cx);
            v.filter.kinds = vec![WikiKind::MagicItem];
            v.toggle(Group::Sheet, "owned", cx);
            let names: Vec<String> = v
                .hits
                .iter()
                .map(|h| v.index.row(*h).name.clone())
                .collect();
            assert!(
                names.iter().any(|n| n == "Bag of Holding"),
                "owned sees the inventory: {names:?}"
            );
            v.note_sheet(None, cx);
            assert!(v.hits.is_empty(), "closing the sheet empties the lens list");
        })
        .unwrap();
    }

    #[gpui::test]
    fn rail_pick_from_the_cached_panel_gates_the_kind(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        view.update(cx, |v, window, cx| {
            let _ = v.render(window, cx); // builds the rail panel
            window.focus(&v.focus_handle, cx);
        })
        .unwrap();
        // The rail's buttons dispatch RailPick; the wiki's handler must
        // gate the list exactly like a direct select_kind would.
        view.update(cx, |_v, window, cx| {
            window.dispatch_action(
                Box::new(RailPick {
                    kind: WikiKind::Class,
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |v, _w, _cx| {
            assert_eq!(v.filter.kinds, vec![WikiKind::Class]);
            assert!(
                v.hits
                    .iter()
                    .all(|&h| v.index.row(h).id.kind == WikiKind::Class)
            );
            let panel = v.rail_panel.clone().expect("rail built");
            assert_eq!(panel.read(_cx).selected, vec![WikiKind::Class]);
        })
        .unwrap();
    }

    #[gpui::test]
    fn library_changes_rebuild_the_wiki_index(cx: &mut TestAppContext) {
        // The agent-scrape path: an MCP write lands a custom spell in
        // the shared library entity; the wiki must show the row without
        // any manual refresh.
        let lib = cx.update(|cx| cx.new(|_| Library::default()));
        let view = cx.update(|cx| {
            cx.new(|cx| {
                let mut v = WikiView::new(corpus(), lib.clone(), None, None, None, cx);
                v.follow_library(cx);
                v
            })
        });
        cx.run_until_parked();
        lib.update(cx, |l, cx| {
            l.spells.insert(
                "Scraped Spark".into(),
                blackletter_types::sheet::spells::Spell {
                    name: "Scraped Spark".into(),
                    level: 1,
                    ..Default::default()
                },
            );
            cx.notify();
        });
        cx.run_until_parked();
        view.read_with(cx, |v, _cx| {
            assert!(
                v.index.rows().iter().any(|r| r.name == "Scraped Spark"),
                "the custom row entered the index"
            );
            assert!(
                v.counts
                    .iter()
                    .any(|(k, n)| *k == WikiKind::Spell && *n > 0),
                "rail counts followed"
            );
        });
    }

    #[gpui::test]
    fn the_rail_scrolls_to_keep_the_active_kind_visible(cx: &mut TestAppContext) {
        // A window too short for all 22 rail kinds: gating a late kind
        // must scroll the rail, and the rail must be a scroll viewport
        // at all (mouse wheel lands on `wiki-rail`).
        let view = cx.open_window(gpui::size(gpui::px(900.), gpui::px(300.)), |_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        view.update(cx, |v, window, cx| window.focus(&v.focus_handle, cx))
            .unwrap();
        // WikiView::new gates on Spell; the first RailPick clears the
        // gate, the second sets Monster (deep in the CORPUS section).
        for _ in 0..2 {
            view.update(cx, |_v, window, cx| {
                window.dispatch_action(
                    Box::new(RailPick {
                        kind: WikiKind::Monster,
                    }),
                    cx,
                );
            })
            .unwrap();
            cx.run_until_parked();
        }
        let panel = view
            .update(cx, |v, _w, _cx| v.rail_panel.clone())
            .unwrap()
            .expect("rail built");
        // Two parked frames: the gate change re-renders the rail (which
        // arms scroll-to-active), and the following frame's layout
        // consumes it against the child bounds.
        cx.run_until_parked();
        assert!(
            panel.read_with(cx, |p, _| p.scroll_offset_y()) < 0.,
            "the rail scrolled to bring the gated kind into view"
        );
    }

    #[gpui::test]
    fn detail_panel_tracks_selection_and_filter(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        cx.run_until_parked();
        view.update(cx, |v, window, cx| {
            let _ = v.render(window, cx); // builds the panel + first push
        })
        .unwrap();
        let panel = view
            .update(cx, |v, _w, _cx| v.detail_panel.clone())
            .unwrap()
            .expect("panel built by render");
        let shown = |cx: &mut TestAppContext| {
            panel.update(cx, |p, _cx| p.detail.as_ref().map(|d| d.name.clone()))
        };
        let selected = |v: &mut WikiView| v.index.row(v.hits[v.sel]).name.clone();

        let want = view.update(cx, |v, _w, _cx| selected(v)).unwrap();
        assert_eq!(shown(cx).as_deref(), Some(want.as_str()), "initial push");

        view.update(cx, |v, _w, cx| v.move_sel(1, cx)).unwrap();
        let want = view.update(cx, |v, _w, _cx| selected(v)).unwrap();
        assert_eq!(shown(cx).as_deref(), Some(want.as_str()), "j follows");

        view.update(cx, |v, _w, cx| v.select_kind(WikiKind::Class, cx))
            .unwrap();
        let want = view.update(cx, |v, _w, _cx| selected(v)).unwrap();
        assert_eq!(shown(cx).as_deref(), Some(want.as_str()), "rail follows");
    }

    #[gpui::test]
    fn open_by_name_selects_the_entry(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        let _ = view.update(cx, |v, _window, cx| {
            // Kind-gated: a spell name finds the spell row.
            assert!(v.open_by_name(Some(WikiKind::Spell), "Acid Arrow", cx));
            let row = v.index.row(v.hits[v.sel]);
            assert_eq!(
                (row.id.kind, row.id.index.as_str()),
                (WikiKind::Spell, "acid-arrow")
            );
            // No kind: feature names resolve across kinds (hyphens fold).
            assert!(v.open_by_name(None, "action surge", cx));
            assert_eq!(v.index.row(v.hits[v.sel]).id.kind, WikiKind::Feature);
            // Unknown names report failure and leave the view alone.
            assert!(!v.open_by_name(None, "xyzzy", cx));
            // `[`/`]` walk the kind gate along the rail, wrapping.
            // (Gate is [Feature] after the action-surge lookup above.)
            v.cycle_kind(1, cx);
            assert_eq!(v.filter.kinds.as_slice(), [WikiKind::Item]);
            v.cycle_kind(-1, cx);
            v.cycle_kind(-1, cx);
            v.cycle_kind(-1, cx);
            assert_eq!(v.filter.kinds.as_slice(), [WikiKind::Spell]);
            // Class detail carries the 1-20 progression matrix.
            assert!(v.open_by_name(Some(WikiKind::Class), "wizard", cx));
            let d = v.selected_detail(cx).unwrap();
            assert_eq!(d.progression.len(), 20);
            assert_eq!(d.progression[0].level, 1);
            assert_eq!(
                d.progression[2].slots[0], 4,
                "wizard L3: four 1st-level slots"
            );
            // Fighters don't cast; their ledger names Action Surge at 2.
            assert!(v.open_by_name(Some(WikiKind::Class), "fighter", cx));
            let d = v.selected_detail(cx).unwrap();
            assert!(d.progression[1].slots.iter().all(|&n| n == 0));
            assert!(
                d.progression[1]
                    .features
                    .iter()
                    .any(|(n, _, _)| n.contains("Action Surge")),
                "fighter L2 names Action Surge"
            );
            // Pinning: the button toggles; order and unpin hold.
            v.pin_selected(cx);
            v.open_by_name(Some(WikiKind::Spell), "fireball", cx);
            v.pin_selected(cx);
            assert_eq!(v.pinned.len(), 2);
            assert_eq!(v.pinned[0].0, WikiKind::Class);
            assert_eq!(v.pinned[1].1, "fireball");
            v.pin_selected(cx); // already pinned -> unpin
            assert_eq!(v.pinned.len(), 1);
            assert_eq!(v.pinned[0].1, "fighter");
            v.unpin(0, cx);
            assert!(v.pinned.is_empty());
        });
    }

    #[gpui::test]
    fn chips_mutate_the_same_ast_the_dsl_mirrors(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        let _ = view.update(cx, |v, _window, cx| {
            // Level 3 + evocation chips narrow the spell list exactly.
            v.toggle(Group::Levels, "3", cx);
            v.toggle(Group::Schools, "evocation", cx);
            assert!(v.hits.iter().all(|&i| {
                let r = v.index.row(i);
                r.id.kind == WikiKind::Spell
                    && r.facets.spell.as_ref().unwrap().level == 3
                    && r.facets.spell.as_ref().unwrap().school == "evocation"
            }));
            assert!(v.hits.iter().any(|&i| v.index.row(i).name == "Fireball"));
            // Tri-state cycle: yes -> no -> any.
            v.toggle(Group::Concentration, "yes", cx);
            assert_eq!(v.filter.facets.concentration, Tri::Yes);
            v.toggle(Group::Concentration, "yes", cx);
            assert_eq!(v.filter.facets.concentration, Tri::Any);
            // Re-clicking a multi-select chip clears it.
            v.toggle(Group::Levels, "3", cx);
            assert!(v.filter.facets.levels.is_empty());
        });
    }

    #[gpui::test]
    fn monster_cr_and_type_chips_gate_the_monster_list(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        let _ =
            view.update(cx, |v, _window, cx| {
                v.select_kind(WikiKind::Monster, cx);
                // The CR vocabulary is dynamic and numeric-sorted: fractions
                // first, integers ascending (lexicographic would sort 10 < 2).
                let crs = v.values_for(Group::ChallengeRating);
                assert!(crs.contains(&"1/4".to_string()));
                assert!(crs.contains(&"3".to_string()));
                assert!(crs.iter().position(|c| c == "2") < crs.iter().position(|c| c == "10"));
                // type:undead chip.
                v.toggle(Group::CreatureTypes, "undead", cx);
                assert!(v.hits.iter().all(|&i| {
                    v.index.row(i).facets.monster.as_ref().unwrap().r#type == "undead"
                }));
                // cr:3 chip narrows to CR-3 undead (SRD: Mummy, Wight).
                v.toggle(Group::ChallengeRating, "3", cx);
                let mut names: Vec<String> = v
                    .hits
                    .iter()
                    .map(|&i| v.index.row(i).name.clone())
                    .collect();
                names.sort();
                assert_eq!(names, vec!["Mummy".to_string(), "Wight".to_string()]);
                // The DSL mirror prints what the chips produced, and a
                // re-click clears the CR pin.
                assert_eq!(
                    print_filter(&v.filter),
                    "kind:monster cr:3 type:undead".to_string()
                );
                v.toggle(Group::ChallengeRating, "3", cx);
                assert!(v.filter.facets.cr.is_none());
            });
    }

    #[gpui::test]
    fn the_strip_parses_dsl_into_the_same_ast(cx: &mut TestAppContext) {
        let library = cx.new(|_| Library::default());
        let wiki =
            cx.add_window(|_window, cx| WikiView::new(corpus(), library, None, None, None, cx));
        let _ = wiki.update(cx, |v, _window, cx| {
            v.field.insert("kind:spell level:3 school:evocation");
            after_wiki_change(v, cx);
            assert!(v.dsl_error.is_none());
            assert_eq!(v.filter.kinds, vec![WikiKind::Spell]);
            assert!(v.hits.iter().all(|&i| {
                let s = v.index.row(i).facets.spell.as_ref().unwrap();
                s.level == 3 && s.school == "evocation"
            }));
            assert!(v.hits.iter().any(|&i| v.index.row(i).name == "Fireball"));
        });
        // Bad syntax: inline error, last good filter untouched.
        let _ = wiki.update(cx, |v, _window, cx| {
            v.field = Field::new("colour:red");
            after_wiki_change(v, cx);
            assert!(v.dsl_error.is_some());
            assert_eq!(v.filter.kinds, vec![WikiKind::Spell]);
        });
    }

    #[gpui::test]
    fn kind_rail_gates_the_list(cx: &mut TestAppContext) {
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, None, None, cx)
        });
        let _ = view.update(cx, |v, _window, cx| {
            v.select_kind(WikiKind::Condition, cx);
            assert_eq!(v.hits.len(), 15);
            // Clicking the active kind opens the gate back to all kinds.
            v.select_kind(WikiKind::Condition, cx);
            assert!(v.hits.len() > 1_000);
        });
    }

    /// A fixture vault (Shale v7 index + note bodies) as the campaign
    /// layer — temp-dir only, never external paths.
    fn campaign_layer(tag: &str) -> (Arc<CampaignIndex>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "bl_wiki_view_campaign_{tag}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        blackletter_types::campaign::fixture::create_fixture_vault(&dir).expect("fixture vault");
        (Arc::new(CampaignIndex::load(&dir)), dir)
    }

    #[gpui::test]
    fn campaign_detail_renders_body_with_clickable_wikilinks(cx: &mut TestAppContext) {
        let (ci, dir) = campaign_layer("body");
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, Some(ci), None, cx)
        });
        let _ = view.update(cx, |v, _window, cx| {
            v.select_kind(WikiKind::Character, cx);
            let wash = v
                .hits
                .iter()
                .position(|&i| v.index.row(i).id.index == "Endara/Wash.md")
                .expect("Wash character row");
            v.sel = wash;
            let d = v.selected_detail(cx).unwrap();
            let text: String = d
                .campaign_body
                .iter()
                .flatten()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(text.contains("Wash Ranger"), "body text renders: {text}");
            assert!(
                !d.campaign_body
                    .iter()
                    .flatten()
                    .any(|s| s.text.contains("---")),
                "frontmatter stripped"
            );
            assert!(
                d.campaign_body
                    .iter()
                    .flatten()
                    .any(|s| s.link.as_deref() == Some("Fire Bolt")),
                "[[Fire Bolt]] is a clickable span: {text}"
            );
            // Clicking the body wikilink moves the cursor: the SRD spell
            // row takes the selection (open_by_name path).
            v.open_campaign_link("Fire Bolt", cx);
            assert_eq!(
                v.selected_entry(),
                Some((WikiKind::Spell, "fire-bolt".to_string()))
            );
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn srd_detail_lists_campaign_citations_and_jumps(cx: &mut TestAppContext) {
        let (ci, dir) = campaign_layer("cites");
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, Some(ci), None, cx)
        });
        let _ = view.update(cx, |v, _window, cx| {
            assert!(v.open_by_name(Some(WikiKind::Spell), "Fire Bolt", cx));
            let d = v.selected_detail(cx).unwrap();
            assert!(
                d.citations
                    .iter()
                    .any(|(k, path)| *k == WikiKind::Character && path == "Endara/Wash.md"),
                "the campaign mention shows as a citation: {:?}",
                d.citations
            );
            // Campaign backlines ride the citations block, not the
            // 'linked from' chips (no duplicate surface).
            assert!(
                !d.back.iter().any(|(_, index, _)| index == "Endara/Wash.md"),
                "campaign backlinks moved to citations"
            );
            // The citation click jumps to the campaign row.
            v.jump(&(WikiKind::Character, "Endara/Wash.md".to_string()), cx);
            assert_eq!(
                v.selected_entry(),
                Some((WikiKind::Character, "Endara/Wash.md".to_string()))
            );
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Campaign layer + an open campaign folder (both tempdir, never
    /// external paths) for the `r` rulings feeder (plan D1).
    fn campaign_pair(tag: &str) -> (Arc<CampaignIndex>, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_wiki_rule_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = dir.join("vault");
        let campaign = dir.join("campaign");
        std::fs::create_dir_all(&campaign).unwrap();
        blackletter_types::campaign::fixture::create_fixture_vault(&vault).expect("fixture vault");
        (Arc::new(CampaignIndex::load(&vault)), vault, campaign)
    }

    fn select_wash(v: &mut WikiView, cx: &mut Context<WikiView>) {
        v.select_kind(WikiKind::Character, cx);
        v.sel = v
            .hits
            .iter()
            .position(|&i| v.index.row(i).id.index == "Endara/Wash.md")
            .expect("Wash character row");
    }

    fn rule_pairs(field: &str, value: &str, anchor: &str) -> Vec<(String, String)> {
        vec![
            ("kind".to_string(), "spell".to_string()),
            ("index".to_string(), "fire-bolt".to_string()),
            ("field".to_string(), field.to_string()),
            ("value".to_string(), value.to_string()),
            ("anchor".to_string(), anchor.to_string()),
        ]
    }

    #[gpui::test]
    fn r_on_a_campaign_row_opens_a_prefilled_ruling_form(cx: &mut TestAppContext) {
        let (ci, _vault, campaign) = campaign_pair("form");
        cx.update(|cx| {
            cx.bind_keys(wiki_keys());
            cx.bind_keys(crate::form::form_keys());
        });
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, Some(ci), Some(campaign), cx)
        });
        view.update(cx, |v, window, cx| {
            window.focus(&v.focus_handle, cx);
            select_wash(v, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "r");
        cx.run_until_parked();
        // Wash links exactly one SRD entry ([[Fire Bolt]]) — the target
        // prefills; field/value/anchor start empty.
        let rows = view
            .update(cx, |v, _window, cx| {
                let form = v.ruling.clone().expect("r opens the ruling form");
                form.read(cx).row_values()
            })
            .unwrap();
        assert_eq!(
            rows[0],
            ("kind", "spell".to_string()),
            "kind prefilled: {rows:?}"
        );
        assert_eq!(rows[1], ("index", "fire-bolt".to_string()));
        assert_eq!(rows[2], ("field", String::new()));
        // escape closes the form without saving anything.
        cx.simulate_keystrokes(view.into(), "escape");
        cx.run_until_parked();
        assert!(
            view.update(cx, |v, _window, _cx| v.ruling.is_none())
                .unwrap(),
            "escape dismisses the ruling form"
        );
        let status = view
            .update(cx, |v, _, _| v.status.clone().unwrap().to_string())
            .unwrap();
        assert!(status.contains("nothing saved"), "{status}");
    }

    #[gpui::test]
    fn r_on_a_non_campaign_row_refuses(cx: &mut TestAppContext) {
        let (ci, _vault, campaign) = campaign_pair("refuse-row");
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(corpus(), library, None, Some(ci), Some(campaign), cx)
        });
        view.update(cx, |v, _window, cx| {
            // Default gate is spells: the selection is an SRD row.
            assert_ne!(v.index.row(v.hits[v.sel]).id.layer, SourceLayer::Campaign);
            v.on_wiki_rule(&WikiRule, _window, cx);
            assert!(v.ruling.is_none(), "no form for an SRD row");
            let status = v.status.clone().unwrap().to_string();
            assert!(status.contains("campaign row"), "{status}");
        })
        .ok();
    }

    #[gpui::test]
    fn rulings_append_merge_and_cite_the_note(cx: &mut TestAppContext) {
        let (ci, _vault, campaign) = campaign_pair("merge");
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(
                corpus(),
                library,
                None,
                Some(ci),
                Some(campaign.clone()),
                cx,
            )
        });
        view.update(cx, |v, _window, cx| {
            select_wash(v, cx);
            // Empty file: the first ruling lands as one entry, cited to
            // the note path (no anchor -> no '#').
            v.save_ruling(&rule_pairs("level", "4", ""), "Endara/Wash.md", cx);
        })
        .ok();
        let path = crate::session::campaign_overrides_path(&campaign);
        let ov = blackletter_types::overrides::Overrides::load(&path).expect("file written");
        assert_eq!(ov.entries.len(), 1);
        assert_eq!(ov.entries[0].kind, WikiKind::Spell);
        assert_eq!(ov.entries[0].index, "fire-bolt");
        assert_eq!(
            ov.entries[0].field,
            blackletter_types::overrides::RuleField::Level(4)
        );
        assert_eq!(ov.entries[0].source, "Endara/Wash.md");
        view.update(cx, |v, _window, cx| {
            // A second field appends; the anchor rides the citation.
            v.save_ruling(
                &rule_pairs("range", "150 feet", "fireball"),
                "Endara/Wash.md",
                cx,
            );
        })
        .ok();
        let ov = blackletter_types::overrides::Overrides::load(&path).expect("still parses");
        assert_eq!(ov.entries.len(), 2, "a new field appends");
        assert_eq!(ov.entries[1].source, "Endara/Wash.md#fireball");
        view.update(cx, |v, _window, cx| {
            // Re-ruling the SAME (kind, index, field) replaces in place.
            v.save_ruling(&rule_pairs("level", "3", ""), "Endara/Wash.md", cx);
            // A bad field value is refused, file untouched.
            v.save_ruling(&rule_pairs("level", "huge", ""), "Endara/Wash.md", cx);
            let status = v.status.clone().unwrap().to_string();
            assert!(status.contains("not saved"), "{status}");
        })
        .ok();
        let ov = blackletter_types::overrides::Overrides::load(&path).expect("still parses");
        assert_eq!(ov.entries.len(), 2, "same-key ruling replaces, not appends");
        assert_eq!(
            ov.entries[0].field,
            blackletter_types::overrides::RuleField::Level(3)
        );
        assert_eq!(ov.entries[0].source, "Endara/Wash.md");
        let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
    }

    #[gpui::test]
    fn ruling_feeder_refuses_without_an_open_campaign(cx: &mut TestAppContext) {
        let (ci, _vault, campaign) = campaign_pair("nocampaign");
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            // campaign_root None: the layer is browsable, but rulings
            // have nowhere to go — refuse, never write.
            WikiView::new(corpus(), library, None, Some(ci), None, cx)
        });
        view.update(cx, |v, _window, cx| {
            select_wash(v, cx);
            v.save_ruling(&rule_pairs("level", "4", ""), "Endara/Wash.md", cx);
            let status = v.status.clone().unwrap().to_string();
            assert!(status.contains("no campaign open"), "{status}");
        })
        .ok();
        assert!(
            !crate::session::campaign_overrides_path(&campaign).exists(),
            "refusal writes nothing"
        );
        let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
    }

    #[gpui::test]
    fn ruling_form_keystrokes_fill_and_save_a_ruling(cx: &mut TestAppContext) {
        // End-to-end: r opens the form, FORM_CTX owns the keyboard (the
        // wiki's search field stays untouched), ctrl-s writes the file.
        let (ci, _vault, campaign) = campaign_pair("keys");
        cx.update(|cx| {
            cx.bind_keys(wiki_keys());
            cx.bind_keys(crate::form::form_keys());
        });
        let view = cx.add_window(|_window, cx| {
            let library = cx.new(|_| Library::default());
            WikiView::new(
                corpus(),
                library,
                None,
                Some(ci),
                Some(campaign.clone()),
                cx,
            )
        });
        view.update(cx, |v, window, cx| {
            window.focus(&v.focus_handle, cx);
            select_wash(v, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "r");
        cx.run_until_parked();
        // Rows: kind(0) index(1) field(2) value(3) anchor(4). Walk to
        // the field row, type it, commit, then the value row.
        cx.simulate_keystrokes(view.into(), "down down enter");
        cx.run_until_parked();
        cx.simulate_input(view.into(), "level");
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "enter down enter");
        cx.run_until_parked();
        cx.simulate_input(view.into(), "4");
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "enter ctrl-s");
        cx.run_until_parked();
        let path = crate::session::campaign_overrides_path(&campaign);
        let ov =
            blackletter_types::overrides::Overrides::load(&path).expect("ctrl-s saved the ruling");
        assert_eq!(ov.entries.len(), 1, "{ov:?}");
        assert_eq!(ov.entries[0].index, "fire-bolt", "prefill rode through");
        assert_eq!(
            ov.entries[0].field,
            blackletter_types::overrides::RuleField::Level(4)
        );
        assert_eq!(ov.entries[0].source, "Endara/Wash.md");
        view.update(cx, |v, _window, _cx| {
            assert!(v.ruling.is_none(), "form dismisses after saving");
            // The strip mirrors the kind gate the test set; what must
            // stay out of it is the form's own keystrokes.
            let text = v.field.text();
            assert!(
                !text.contains("level") && !text.contains('4'),
                "form keystrokes never reached the strip: {text:?}"
            );
        })
        .ok();
        let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
    }
}
