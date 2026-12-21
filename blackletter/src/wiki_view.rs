//! Wiki tab (plan wiki Phase D): search field, kind rail, hit list, and
//! a detail pane with cross-links and backlinks. Filter chips (Phase E)
//! sit on the same `WikiFilter` AST; the DSL bar mirrors it. The view
//! keeps an [`OwnedIndex`] (the GPUI entity can't hold a struct borrowing
//! the `Arc<Corpus>` it owns); detail text is re-fetched typed via
//! `find_entry` when a row is selected.

use gpui::{
    self, AbsoluteLength, App, Context, DefiniteLength, Div, Entity, FocusHandle, Focusable,
    KeyBinding, Length, Render, ScrollStrategy, SharedString, SizeRefinement, Stateful,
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
        WikiFieldNext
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

/// Keys the wiki answers: the shared field table plus list navigation.
/// Printable characters reach the field through the input handler, so
/// `j`/`k` stay typeable in the search box.
#[must_use]
pub fn wiki_keys() -> Vec<KeyBinding> {
    // Normal mode (WIKI_CTX): chords. Insert mode (WIKI_INSERT_CTX):
    // the shared field table. Which one is live follows focus in render.
    let mut kb = field_keys(WIKI_INSERT_CTX);
    let ins = Some(WIKI_INSERT_CTX);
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
    kb.push(KeyBinding::new("tab", WikiFieldNext, ctx));
    kb.push(KeyBinding::new("tab", WikiFieldNext, ins));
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
            | Group::CreatureTypes => return None,
        })
    }
}

pub struct WikiView {
    focus_handle: FocusHandle,
    /// Vim-ish: true = a field takes printable keys; false = chords only.
    insert: bool,
    /// Which bar `i` returns to: true when the DSL bar was used last.
    dsl_last: bool,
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
    /// Dynamic chip vocabularies (Schools/Classes/Properties).
    dynamic_values: Vec<(Group, Vec<String>)>,
    /// The DSL bar (text mirror of the chip state), built on first
    /// render: it needs a handle to the wiki entity, which only exists
    /// once `new` has returned.
    dsl: Option<Entity<DslField>>,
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
    /// Session-scoped pinned entries, shown as jump chips above the list.
    pinned: Vec<WikiRef>,
    /// One-shot feedback line shown in place of the match-count line.
    status: Option<SharedString>,
}

/// Everything the detail pane renders, owned (so no borrow of the
/// corpus or `self` has to outlive the element tree).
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
}

/// One run of body text: plain, or a clickable wikilink (the `link`
/// is the anchor-stripped target, as `CampaignIndex::resolve` takes it).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BodySpan {
    pub(crate) text: String,
    pub(crate) link: Option<String>,
}

/// One row of a class/subclass 1-20 progression table.
struct ProgressRow {
    level: i32,
    prof: i32,
    /// Compact spell-slot summary, e.g. "1:4 2:3" (empty = no casting).
    slots: String,
    /// Feature names gained at this level, joined.
    features: String,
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
            .map(|k| {
                (
                    *k,
                    self.index.rows().iter().filter(|r| r.id.kind == *k).count(),
                )
            })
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
            let n = index.rows().iter().filter(|r| r.id.kind == *k).count();
            counts.push((*k, n));
        }
        let mut me = Self {
            focus_handle: cx.focus_handle(),
            insert: false,
            dsl_last: false,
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
            dynamic_values: Vec::new(),
            dsl: None,
            chips: None,
            detail_panel: None,
            rail_panel: None,
            rail_sig: Vec::new(),
            chip_sig: String::new(),
            theme_gen: 0,
            has_sheet: false,
            sheet_char: None,
            pinned: Vec::new(),
            root,
            status: None,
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
        panel.update(cx, |p, cx| {
            p.selected = self.filter.kinds.clone();
            // Counts ride the same push: a library reload changes them
            // without moving the kind gate (2026-12-04 watcher).
            p.counts = self.counts.clone();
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
            p.detail = d;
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
        if self.dsl_last {
            if let Some(dsl) = self.dsl.clone() {
                let fh = dsl.read(cx).focus_handle.clone();
                window.focus(&fh, cx);
            }
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// `tab`: hop between the search and DSL bars, either way.
    fn on_field_next(&mut self, _: &WikiFieldNext, window: &mut Window, cx: &mut Context<Self>) {
        self.insert = true;
        let dsl_at_focus = self
            .dsl
            .as_ref()
            .is_some_and(|d| d.read(cx).focus_handle.is_focused(window));
        self.dsl_last = !dsl_at_focus;
        if dsl_at_focus {
            let fh = self.focus_handle.clone();
            window.focus(&fh, cx);
        } else if let Some(dsl) = self.dsl.clone() {
            let fh = dsl.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    /// `p`: toggle a pin on the selected entry.
    fn on_wiki_pin(&mut self, _: &WikiPin, _window: &mut Window, cx: &mut Context<Self>) {
        self.pin_selected(cx);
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
                    Some((lo, hi))
                        if (lo - want).abs() < 0.01 || (hi - want).abs() < 0.01 =>
                    {
                        None
                    }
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
        }
        self.sel = 0;
        self.refilter(cx);
        self.sync_bar(cx);
        cx.notify();
    }

    /// Reprint the DSL bar from the AST (chips are the source of truth;
    /// the bar shows users the syntax their clicks are producing).
    fn sync_bar(&self, cx: &mut Context<Self>) {
        if let Some(dsl) = &self.dsl {
            let text = print_filter(&self.filter);
            dsl.update(cx, |d, cx| d.set_text(&text, cx));
        }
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
    pub fn rail_counts(&self) -> &[(WikiKind, usize)] {
        &self.counts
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
        self.sync_detail(cx);
        self.sync_bar(cx);
        cx.notify();
        true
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

    fn jump(&mut self, target: &WikiRef, cx: &mut Context<Self>) {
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
        self.sync_detail(cx);
        self.sync_bar(cx);
        cx.notify();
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
        let paragraphs = entry.map_or_else(Vec::new, |e| e.detail());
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
        // Class/subclass rows carry the 1-20 progression matrix.
        let mut progression: Vec<ProgressRow> = match row.id.kind {
            WikiKind::Class | WikiKind::Subclass => self
                .corpus
                .levels
                .iter()
                .filter(|l| match row.id.kind {
                    WikiKind::Class => l.class.index == row.id.index && l.subclass.is_none(),
                    _ => l.subclass.as_ref().is_some_and(|s| s.index == row.id.index),
                })
                .map(|l| {
                    let mut slots = String::new();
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
                            if let Some(c) = n
                                && c > 0
                            {
                                if !slots.is_empty() {
                                    slots.push(' ');
                                }
                                slots.push_str(&format!("{}:{c}", i + 1));
                            }
                        }
                    }
                    ProgressRow {
                        level: l.level,
                        prof: l.prof_bonus,
                        slots,
                        features: l
                            .features
                            .iter()
                            .map(|f| f.name.clone())
                            .collect::<Vec<_>>()
                            .join(", "),
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        progression.sort_by_key(|p| p.level);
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

/// `$after` hook for `field_key_actions!`: every text change re-filters.
pub fn after_wiki_change(v: &mut WikiView, cx: &mut Context<WikiView>) {
    let q = v.field.text().trim().to_lowercase();
    v.filter.text = q.split_whitespace().map(str::to_string).collect();
    v.sel = 0;
    v.refilter(cx);
    v.sync_bar(cx);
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
        // Pin chips are built up front too: the loop borrows `self` and
        // the RPIT return type can't capture it (same reason as the rail).
        let mut pin_chips: Vec<_> = Vec::new();
        for (i, (k, idx)) in self.pinned.iter().enumerate() {
            let (k, idx) = (*k, idx.clone());
            let name = self
                .index
                .find(k, &idx)
                .map_or_else(|| idx.clone(), |j| self.index.row(j).name.clone());
            let bubble = div()
                .id(("wiki-pin", i))
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(theme::surface())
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
                        .child("x")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.unpin(i, cx);
                            // The bubble's own click would also jump.
                            cx.stop_propagation();
                        })),
                )
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.jump(&(k, idx.clone()), cx);
                }));
            pin_chips.push(bubble.into_any_element());
        }

        // The kind rail lives in its own cached entity: 13 buttons that
        // repaint only when the kind gate moves.
        if self.rail_panel.is_none() {
            let panel = cx.new(|_app| RailPanel {
                counts: self.counts.clone(),
                selected: self.filter.kinds.clone(),
                scroll: gpui::ScrollHandle::new(),
                last_selected: Vec::new(),
            });
            self.rail_panel = Some(panel);
            self.rail_sig = self.filter.kinds.clone();
        }
        let rail_panel = self
            .rail_panel
            .clone()
            .expect("just built")
            .cached(StyleRefinement {
                size: SizeRefinement {
                    width: Some(Length::Definite(DefiniteLength::Absolute(
                        AbsoluteLength::Pixels(px(170.)),
                    ))),
                    // Fill the pane, do not grow with the buttons: an
                    // Auto height would size the rail to its content and
                    // the scroll viewport would never engage.
                    height: Length::Definite(DefiniteLength::Fraction(1.0)).into(),
                },
                ..Default::default()
            });
        // Facet chips live in their own entity (ChipPanel); see refilter
        // for the signature that decides when it repaints.
        if self.chips.is_none() {
            let panel = cx.new(|_app| ChipPanel::new());
            self.chips = Some(panel);
            self.sync_chips(cx);
        }
        let chip_panel = self.chips.clone().expect("just built");
        // `cached` lays the panel out at this fixed style and freezes its
        // subtree (render + taffy + paint) until the panel itself is
        // notified — i.e. until `sync_chips` pushes a filter change.
        // Without it, ~50 chips re-layout every frame the wiki repaints.
        let chip_panel = chip_panel.cached(StyleRefinement {
            size: SizeRefinement {
                width: Some(Length::Definite(DefiniteLength::Fraction(1.0))),
                // ~8 chip rows: enough that the spell group order
                // (compact groups first) keeps `save` above the fold.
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
        // Cached at flex-1 with zero minimums: the pane's subtree (long
        // text, tables, chips) skips render/layout/paint until
        // `sync_detail` notifies it.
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
        let weak = cx.entity().downgrade();
        let dsl = self
            .dsl
            .get_or_insert_with(|| cx.new(|cx| DslField::new(weak.clone(), cx)));
        let dsl_error = dsl.read(cx).error.clone();
        let total = self.hits.len();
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
            .on_action(cx.listener(Self::on_field_next))
            .on_action(cx.listener(Self::on_wiki_pin))
            .on_action(cx.listener(|this, ev: &RowSelected, _window, cx| {
                this.sel = ev.ix.min(this.hits.len().saturating_sub(1));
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
            // The field_key_actions! macro deliberately omits the
            // destructive/caret keys (the sheet needs custom backspace);
            // the wiki and DSL bar register them like the picker does.
            // All of them bail while the ruling form owns the keyboard:
            // FORM_CTX rebinds the same actions, and handlers bubble to
            // ancestors — unguarded, form keystrokes would edit the
            // wiki's own search field.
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
            // Top rows (search, DSL, chips, pins) keep padded margins;
            // the pane row below docks edge-to-edge (§2 docked panes).
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    // Top: search field + match count.
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .id("wiki-search-box")
                                    .w(px(360.))
                                    .on_click(cx.listener(|this, _, window, _cx| {
                                        this.insert = true;
                                        this.dsl_last = false;
                                        let fh = this.focus_handle.clone();
                                        window.focus(&fh, _cx);
                                    }))
                                    .child(FieldElement::new(cx.entity())),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if self.insert {
                                        theme::good()
                                    } else {
                                        theme::faint()
                                    })
                                    .child(self.status.clone().unwrap_or_else(|| {
                                        // Key hints live in the root hotkey tray
                                        // (design-language.md §2); this line is
                                        // count + transient status only.
                                        if self.insert {
                                            SharedString::default()
                                        } else {
                                            format!("{total} matches").into()
                                        }
                                    })),
                            ),
                    )
                    // DSL bar: the text mirror. Optional — every filter it can
                    // express, the chips set too; errors never clobber the
                    // last good filter.
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            // Same left edge + width as the search box above; the
                            // label sits right of the field to mirror the hint line.
                            .child(div().w(px(360.)).child(dsl.clone()))
                            .child(div().text_xs().text_color(theme::dim()).child("filter"))
                            .when_some(dsl_error, |d, e| {
                                d.child(div().text_xs().text_color(theme::danger()).child(e))
                            }),
                    )
                    // Facet chips: the primary filter surface.
                    .child(chip_panel.into_any_element())
                    // Pinned entries: jump chips with a sibling x to drop them.
                    .when(!pin_chips.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .items_center()
                                .child(div().text_xs().text_color(theme::dim()).child("pinned:"))
                                .children(pin_chips),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    // Rail | hairline | hit list | hairline | detail.
                    .child(div().bg(theme::surface()).p_1().min_h_0().child(rail_panel))
                    .child(div().w(px(1.)).bg(theme::border()))
                    // Hit list: virtualized — only visible rows are
                    // built, laid out, and painted per frame.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(430.))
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
                    // Detail pane: its own cached entity (see ChipPanel
                    // for the reasoning); repaints only when `sync_detail`
                    // pushes. The elevated fill separates it from the list.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .bg(theme::surface_alt())
                            .p_2()
                            .child(detail_panel),
                    ),
            );
        // The ruling form rides the sheet's scrim treatment. While it is
        // open the selection/clipboard macro is NOT attached: its
        // handlers mutate the wiki's own search field, and FORM_CTX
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
    selected: Vec<WikiKind>,
    /// Scroll viewport: 22 kinds no longer fit the pane. The handle
    /// lives here (the entity is cached) so the offset survives syncs.
    scroll: gpui::ScrollHandle,
    /// The gate as of the last render; a change is what triggers the
    /// scroll-to-active — a plain re-render must not fight the user's
    /// own wheeling.
    last_selected: Vec<WikiKind>,
}

impl RailPanel {
    #[must_use]
    fn scroll_offset_y(&self) -> f32 {
        f32::from(self.scroll.offset().y)
    }
}

impl Render for RailPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // The gate moved: put the active kind on screen.
        if self.selected != self.last_selected {
            self.last_selected = self.selected.clone();
            if let [kind] = self.selected.as_slice()
                && let Some(slot) = self.counts.iter().position(|(k, _)| *k == *kind)
            {
                self.scroll.scroll_to_item(slot);
            }
        }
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
        div()
            .id("wiki-rail")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .children(buttons)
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
}

impl DetailPanel {
    fn badge(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
        pill(text, color)
    }

    fn new() -> Self {
        Self { detail: None }
    }

    fn link_chip(kind: WikiKind, index: String, name: String, slot: usize) -> Stateful<Div> {
        let idx = index;
        div()
            .id(("wiki-link", slot))
            .cursor_pointer()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(theme::surface_alt())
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
}

impl Render for DetailPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let base = div()
            .id("wiki-detail")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        let Some(d) = self.detail.as_ref() else {
            return base
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::muted())
                        .child("Pick a row to see the entry"),
                )
                .into_any();
        };
        let links_n = !d.links.is_empty();
        let back_n = !d.back.is_empty();
        let chips: Vec<_> = d
            .links
            .iter()
            .enumerate()
            .map(|(slot, (k, idx, name))| Self::link_chip(*k, idx.clone(), name.clone(), slot))
            .collect();
        let back_chips: Vec<_> = d
            .back
            .iter()
            .enumerate()
            .map(|(slot, (k, idx, name))| {
                Self::link_chip(*k, idx.clone(), name.clone(), 1_000 + slot)
            })
            .collect();
        base.child(
            div()
                .flex()
                .gap_2()
                .items_baseline()
                .child(div().text_lg().child(d.name.clone()))
                .when_some(d.save.clone(), |dd, s| {
                    dd.child(Self::badge(format!("{s} save"), theme::arcane()))
                })
                .when(d.conc, |dd| dd.child(Self::badge("conc", theme::warn())))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::faint())
                        .child(format!("{} · {}", d.kind_label, d.layer)),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme::muted())
                .child(d.summary.clone()),
        )
        // Campaign-note body (campaign plan C3): lines of spans; a
        // resolved [[wikilink]] dispatches CampaignLink, everything
        // else (markdown, unresolved links) is plain text.
        .children(d.campaign_body.iter().enumerate().map(|(li, spans)| {
            div()
                .flex()
                .flex_wrap()
                .text_sm()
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
        }))
        // Campaign citations on SRD/library rows: notes in the vault
        // that link this entry's name (max 5; click jumps to the row).
        .when(!d.citations.is_empty(), |dd| {
            dd.children(d.citations.iter().enumerate().map(|(slot, (k, path))| {
                let (kind, path) = (*k, path.clone());
                div()
                    .id(("wiki-cite", slot))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(theme::arcane())
                    .child(format!("mentioned in: {path}"))
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(OpenLink {
                                kind,
                                index: path.clone().into(),
                            }),
                            cx,
                        );
                    })
            }))
        })
        .when(!d.house_rules.is_empty(), |dd| {
            // The house-rule join: ruled fields above the SRD prose,
            // each with its citation (roadmap item 3).
            dd.child(Self::badge("HOUSE RULE", theme::warn()))
                .children(d.house_rules.iter().map(|(field, value, source)| {
                    div()
                        .text_xs()
                        .text_color(theme::subtext())
                        .child(format!("{field} = {value}  —  {source}"))
                }))
        })
        .when(d.addable, |dd| {
            // flex row: a bare div in the detail column would stretch to
            // full width and read as a gold bar, not a button.
            dd.child(
                div().flex().child(
                    div()
                        .id("wiki-add")
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(theme::accent())
                        .text_xs()
                        .text_color(theme::accent_text())
                        .child("add to sheet (f2)")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(WikiAdd), cx)),
                ),
            )
        })
        // flex row (like the add button): a bare div in the detail
        // column stretches full-width, and a surface_alt fill on the
        // surface_alt pane reads as no button at all (user report).
        .child(
            div().flex().child(
                div()
                    .id("wiki-pin-add")
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border_strong())
                    .text_xs()
                    .text_color(theme::subtext())
                    .child(if d.pinned { "unpin" } else { "pin" })
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(WikiPin), cx)),
            ),
        )
        .map(|dd| match d.on_sheet {
            Some(true) => dd.child(Self::badge("owned", theme::good())),
            Some(false) => dd.child(Self::badge("not owned", theme::muted())),
            None => dd,
        })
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
        .children(
            d.paragraphs
                .iter()
                .map(|p| div().text_sm().child(p.clone())),
        )
        .when(!d.progression.is_empty(), |dd| {
            dd.child(
                div()
                    .text_xs()
                    .text_color(theme::dim())
                    .child("progression (pb = prof bonus)"),
            )
            .children(d.progression.iter().map(|p| {
                let mut line = format!("{}   PB +{}", p.level, p.prof);
                if !p.slots.is_empty() {
                    line.push_str(&format!("   [{}]", p.slots));
                }
                if !p.features.is_empty() {
                    line.push_str(&format!("   {}", p.features));
                }
                div().text_xs().child(line)
            }))
        })
        .when(links_n, |dd| {
            dd.child(div().text_xs().text_color(theme::dim()).child("links to"))
                .child(div().flex().flex_wrap().gap_1().children(chips))
        })
        .when(back_n, |dd| {
            dd.child(
                div()
                    .text_xs()
                    .text_color(theme::dim())
                    .child("linked from"),
            )
            .child(div().flex().flex_wrap().gap_1().children(back_chips))
        })
        .into_any()
    }
}

/// The DSL bar: a second field entity (one `Field` per `FieldOwner`),
/// pushing parsed filters into the wiki and pulling printed filters back
/// out of it. A parse error keeps the last good filter and shows the
/// message inline — the text path can never wedge the view.
pub struct DslField {
    focus_handle: FocusHandle,
    field: Field,
    error: Option<String>,
    wiki: WeakEntity<WikiView>,
}

impl DslField {
    fn new(wiki: WeakEntity<WikiView>, cx: &mut App) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            field: Field::new(""),
            error: None,
            wiki,
        }
    }

    fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.field.text() == text {
            return;
        }
        self.field = Field::new(text);
        self.field.caret_to_end();
        self.error = None;
        cx.notify();
    }
}

/// `$after` hook: parse the bar and push the AST into the wiki.
pub fn after_dsl_change(d: &mut DslField, cx: &mut Context<DslField>) {
    let text = d.field.text().to_string();
    match parse_dsl(&text) {
        Ok(f) => {
            d.error = None;
            let _ = d.wiki.update(cx, |v, cx| {
                v.filter = f;
                v.sel = 0;
                v.refilter(cx);
                cx.notify();
            });
        }
        Err(e) => {
            d.error = Some(e.to_string());
        }
    }
    cx.notify();
}

impl FieldOwner for DslField {
    fn field(&self) -> &Field {
        &self.field
    }

    fn field_active(&self, cx: &App) -> bool {
        self.wiki.upgrade().is_some_and(|w| w.read(cx).insert)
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

impl gpui::EntityInputHandler for DslField {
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
        self.field.replace_utf16(range_utf16, new_text);
        after_dsl_change(self, cx);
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

impl Focusable for DslField {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DslField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = div()
            .id("dsl-bar")
            .w(px(420.))
            .track_focus(&self.focus_handle)
            .on_click(cx.listener(|this, _, window, cx| {
                let fh = this.focus_handle.clone();
                window.focus(&fh, cx);
                if let Some(wiki) = this.wiki.upgrade() {
                    wiki.update(cx, |v, cx| {
                        v.insert = true;
                        v.dsl_last = true;
                        cx.notify();
                    });
                }
            }))
            .child(FieldElement::new(cx.entity()))
            .on_action(
                cx.listener(|this, _: &crate::field::FieldBackspace, _window, cx| {
                    this.field_mut().backspace();
                    after_dsl_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldDelete, _window, cx| {
                    this.field_mut().delete_forward();
                    after_dsl_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _window, cx| {
                    this.field_mut().delete_word_back();
                    after_dsl_change(this, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldLeft, _window, cx| {
                    this.field_mut().step_caret(-1);
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldRight, _window, cx| {
                    this.field_mut().step_caret(1);
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldSubmit, window, cx| {
                    // enter commits like esc leaves: the bar keeps its
                    // text, the wiki drops back to normal mode.
                    if let Some(wiki) = this.wiki.upgrade() {
                        let fh = wiki.update(cx, |v, _cx| {
                            v.insert = false;
                            v.focus_handle.clone()
                        });
                        window.focus(&fh, cx);
                    }
                    cx.notify();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::field::FieldCancel, window, cx| {
                    // esc leaves insert mode; the bar keeps its text.
                    if let Some(wiki) = this.wiki.upgrade() {
                        let fh = wiki.update(cx, |v, _cx| {
                            v.insert = false;
                            v.focus_handle.clone()
                        });
                        window.focus(&fh, cx);
                    }
                    cx.notify();
                }),
            );
        crate::field_key_actions!(base, cx, after_dsl_change)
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
            // The DSL bar must re-print too: a jump synced it once, and a
            // stale bar would silently clobber the filter on next edit.
            let dsl = v.dsl.clone().expect("dsl built by first render");
            let bar = dsl.read(cx).field.text().to_string();
            assert!(bar.contains("class"), "rail click re-prints the bar: {bar}");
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
        // tab toggles both ways: to the DSL bar, then back.
        cx.simulate_keystrokes(view.into(), "tab");
        cx.run_until_parked();
        let _ = view.update(cx, |v, window, cx| {
            let dsl = v.dsl.clone().expect("dsl built by first render");
            assert!(dsl.read(cx).focus_handle.is_focused(window));
        });
        cx.simulate_keystrokes(view.into(), "tab");
        cx.run_until_parked();
        let _ = view.update(cx, |v, window, _cx| {
            assert!(v.focus_handle.is_focused(window))
        });
        // esc: back to normal — j scrolls again, text survives.
        cx.simulate_keystrokes(view.into(), "escape");
        cx.run_until_parked();
        cx.simulate_keystrokes(view.into(), "j");
        cx.run_until_parked();
        let _ = view.update(cx, |v, _window, _cx| {
            assert_eq!(v.field.text(), "fire", "esc preserves the text");
            assert!(!v.insert);
            assert_eq!(v.sel, 1, "j scrolls the fire-hits");
        });
        // i returns to the bar used last: tab to DSL, esc, i -> DSL again.
        cx.simulate_keystrokes(view.into(), "tab escape i");
        cx.run_until_parked();
        let _ = view.update(cx, |v, window, cx| {
            let dsl = v.dsl.clone().expect("dsl built by first render");
            assert!(
                dsl.read(cx).focus_handle.is_focused(window),
                "i finds last bar"
            );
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
            let dsl = v.dsl.clone().expect("dsl built on first render");
            assert!(dsl.read(cx).field.text().contains("owned:yes"));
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
            // The pushed state must reach the cached chip panel too.
            let panel = v.chips.clone().expect("chips built by first render");
            let has_row = panel.read(cx).rows.iter().any(|(g, _)| *g == Group::Sheet);
            assert!(has_row, "chip panel gained the sheet row");
            // The DSL path leaves kinds empty (no kind: token); the
            // lens row must survive that gate too.
            v.filter.kinds = Vec::new();
            v.refilter(cx);
            let has_row = panel.read(cx).rows.iter().any(|(g, _)| *g == Group::Sheet);
            assert!(has_row, "ungated kinds keep the sheet row");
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
        // gate, the second sets Character.
        for _ in 0..2 {
            view.update(cx, |_v, window, cx| {
                window.dispatch_action(
                    Box::new(RailPick {
                        kind: WikiKind::Character,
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
            assert!(d.progression[2].slots.contains("1:4"), "wizard L3 slots");
            // Fighters don't cast; their matrix names Action Surge at 2.
            assert!(v.open_by_name(Some(WikiKind::Class), "fighter", cx));
            let d = v.selected_detail(cx).unwrap();
            assert!(d.progression[1].slots.is_empty());
            assert!(d.progression[1].features.contains("Action Surge"));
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
        let _ = view.update(cx, |v, _window, cx| {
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
            let mut names: Vec<String> =
                v.hits.iter().map(|&i| v.index.row(i).name.clone()).collect();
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
    fn dsl_bar_pushes_into_the_same_ast(cx: &mut TestAppContext) {
        let library = cx.new(|_| Library::default());
        let wiki =
            cx.add_window(|_window, cx| WikiView::new(corpus(), library, None, None, None, cx));
        let weak = wiki.entity(cx).unwrap().downgrade();
        let bar = cx.add_window(|_window, cx| DslField::new(weak.clone(), cx));
        let _ = bar.update(cx, |d, _window, cx| {
            d.field.insert("kind:spell level:3 school:evocation");
            after_dsl_change(d, cx);
            assert!(d.error.is_none());
        });
        let _ = wiki.update(cx, |v, _window, _cx| {
            assert_eq!(v.filter.kinds, vec![WikiKind::Spell]);
            assert!(v.hits.iter().all(|&i| {
                let s = v.index.row(i).facets.spell.as_ref().unwrap();
                s.level == 3 && s.school == "evocation"
            }));
            assert!(v.hits.iter().any(|&i| v.index.row(i).name == "Fireball"));
        });
        // Bad syntax: inline error, last good filter untouched.
        let _ = bar.update(cx, |d, _window, cx| {
            d.field = Field::new("colour:red");
            after_dsl_change(d, cx);
            assert!(d.error.is_some());
        });
        let _ = wiki.update(cx, |v, _window, _cx| {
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
            assert!(v.field.text().is_empty(), "the search field stayed clean");
        })
        .ok();
        let _ = std::fs::remove_dir_all(campaign.parent().unwrap());
    }
}
