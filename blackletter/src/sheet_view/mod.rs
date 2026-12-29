//! Sheet mode: the editable character document + three-column layout.
//!
//! Layout (plan Task 3.1): left = section nav, center = the section form,
//! right = an always-visible summary card. The view never recomputes
//! modifiers — every number on screen comes from the engine's derived
//! getters (`armor_class_total()`, `skill_check()`, `passive_senses()`, …).

mod combat;
mod companions;
mod conditions;
mod diffs;
mod doc;
mod features;
mod fields;
mod inventory;
mod levelup;
mod library;
mod render;
mod rolls;
mod sections;
mod spells;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use blackletter_types::{
    Item, Score,
    class::CastingMechanic,
    condition::{Condition, ConditionKind},
    damage::DamageType,
    database::corpus::Corpus,
    database::grants::{grant_for, name_eq},
    library::Library,
    roll::Advantage,
    sheet::companion::CompanionStats,
    sheet::feature::Effect,
    sheet::grant::Modifiers,
    sheet::proficiencies::{ArmorProf, WeaponProf},
    skills::Skill,
    wiki::WikiKind,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    KeyBinding, SharedString, StatefulInteractiveElement, WeakEntity, Window, actions, div,
    prelude::*,
};

pub use doc::SheetDoc;

use crate::asi_view::{ASI_CTX, AsiOutcome, AsiView};
use crate::class_view::{CLASS_CTX, ClassInfoView, ClassNext, ClassPrev, CloseClassInfo};
use crate::design;
use crate::field::{Field, FieldElement, FieldOwner};
use crate::picker::{PickKind, Picker, PickerOutcome};
use crate::root::RootView;
use crate::theme;

pub const SHEET_CTX: &str = "Sheet";

actions!(
    sheet,
    [
        WikiLookUp,
        Save,
        Undo,
        Redo,
        NextSection,
        PrevSection,
        EditName,
        SelectClassUp,
        SelectClassDown,
        LevelUp,
        LevelDown,
        AddClass,
        ToggleRow,
        QuickDamage,
        QuickHeal,
        RestoreSlot,
        CycleDamageType,
        RollDeathSave,
        ShortRest,
        LongRest,
        TrayAttack,
        TraySave,
        TrayCheck,
        TrayDamage,
        OpenPicker,
        NewCustom,
        ExpandRow,
        UseCharge,
        DeleteGrant,
        RemoveClass,
        SwapSpell,
        SwapCompanionForm,
        SwapCompanionFormBack,
        CycleChoiceBack,
    ]
);

pub fn keybindings() -> Vec<KeyBinding> {
    let ctx = Some(SHEET_CTX);
    let mut kb: Vec<KeyBinding> = Vec::new();
    macro_rules! bind {
        ($($key:literal => $action:ident),* $(,)?) => {
            $( kb.push(KeyBinding::new($key, $action, ctx)); )*
        };
    }
    bind!(
        // NB: not tab/shift-tab — gpui's default focus traversal fires even
        // when a context binding matches, which silently steals input focus
        // from the view's Field. Brackets keep the keyboard contract honest.
        "]" => NextSection,
        "[" => PrevSection,
        "j" => SelectClassDown,
        "k" => SelectClassUp,
        // NB: symbol keys are bound by the CHARACTER gpui's Wayland layer
        // produces ("=", "+", "-", not =/+/"minus") — a named
        // keysym never matches live keystrokes (found live 2026-11-24).
        // "add"/"subtract" are the numpad keys (KP_Add -> "add").
        "+" => LevelUp,
        "=" => LevelUp,
        "add" => LevelUp,
        "-" => LevelDown,
        "subtract" => LevelDown,
        "m" => AddClass,
        // enter is the READ key (expand description / class details);
        // rename lives on `e` and only does anything on the Basic tab.
        "enter" => ExpandRow,
        "e" => EditName,
        "space" => ToggleRow,
        "u" => UseCharge,
        "shift-d" => DeleteGrant,
        "shift-r" => SwapSpell,
        "shift-m" => RemoveClass,
        "g" => SwapCompanionForm,
        "shift-g" => SwapCompanionFormBack,
        "shift-t" => CycleChoiceBack,
        "d" => QuickDamage,
        "f" => QuickHeal,
        "z" => RestoreSlot,
        "t" => CycleDamageType,
        "r" => RollDeathSave,
        "s" => ShortRest,
        "shift-s" => LongRest,
        "a" => TrayAttack,
        "v" => TraySave,
        "c" => TrayCheck,
        "x" => TrayDamage,
        "/" => OpenPicker,
        "n" => NewCustom,
        "w" => WikiLookUp,
        "ctrl-z" => Undo,
        "ctrl-shift-z" => Redo,
        "ctrl-s" => Save,
    );
    kb
}

/// The left-nav sections (plan Task 3.1 list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Basic,
    Abilities,
    Skills,
    Combat,
    Spells,
    Inventory,
    Purse,
    Companions,
    Features,
    Conditions,
    Notes,
}

impl Section {
    const ALL: [Section; 11] = [
        Section::Basic,
        Section::Abilities,
        Section::Skills,
        Section::Combat,
        Section::Spells,
        Section::Inventory,
        Section::Purse,
        Section::Companions,
        Section::Features,
        Section::Conditions,
        Section::Notes,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Basic => "Basic",
            Section::Abilities => "Abilities",
            Section::Skills => "Skills & Saves",
            Section::Combat => "Combat",
            Section::Spells => "Spells",
            Section::Inventory => "Inventory",
            Section::Purse => "Purse",
            Section::Companions => "Companions",
            Section::Features => "Features & Feats",
            Section::Conditions => "Conditions",
            Section::Notes => "Notes",
        }
    }

    fn next(self) -> Section {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap();
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    fn prev(self) -> Section {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap();
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// What the one-line field is currently editing.
#[derive(Debug, Clone, Copy)]
enum FieldTarget {
    Name,
    /// Numeric prompt: damage or heal amount.
    Amount(bool),
    /// New inventory item name prompt.
    NewItem,
    /// Dice-tray roll prompt.
    Roll(RollKind),
    /// Purse: add coins (credit).
    PurseAdd,
    /// Purse: spend coins (smart change).
    PurseSpend,
    /// Purse: set one denomination exactly.
    PurseSet,
    /// Purse: new gem / art object name.
    NewGem,
}

/// What the dice tray is prompting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollKind {
    Attack,
    Save,
    Check,
    Damage,
}

/// The six ability rows in the Abilities section.
const SCORE_ROWS: [Score; 6] = [
    Score::Str,
    Score::Dex,
    Score::Con,
    Score::Int,
    Score::Wis,
    Score::Cha,
];

/// The action rows in the Combat section.
const COMBAT_ROWS: usize = 14;
const COMBAT_LABELS: [&str; COMBAT_ROWS] = [
    "apply damage (amount via d)",
    "heal (amount via enter)",
    "HP bonus (+/-)",
    "AC flat override (space toggles)",
    "gold (+/-)",
    "exhaustion (+/-)",
    "short rest (space)",
    "long rest (space)",
    "spend hit die (space)",
    "roll death save (space)",
    "xp (+/- by 100)",
    "death save successes (+/-)",
    "death save failures (+/-)",
    "stable (space toggles)",
];

/// The six toggleable proficiency categories (Skills section rows
/// 24..30); specific/tool proficiencies display below, read-only.
const PROF_LABELS: [(&str, ProfKind); 6] = [
    ("light armor", ProfKind::Armor(ArmorProf::Light)),
    ("medium armor", ProfKind::Armor(ArmorProf::Medium)),
    ("heavy armor", ProfKind::Armor(ArmorProf::Heavy)),
    ("shields", ProfKind::Armor(ArmorProf::Shields)),
    ("simple weapons", ProfKind::Weapon(WeaponProf::Simple)),
    ("martial weapons", ProfKind::Weapon(WeaponProf::Martial)),
];

#[derive(Debug, Clone, Copy)]
enum ProfKind {
    Armor(ArmorProf),
    Weapon(WeaponProf),
}

/// A level-up confirmed in the overlay but not yet applied: the ASI
/// decision (feat or ability bumps) has to land first, and cancelling
/// it drops this so the sheet is never left half-improved.
struct PendingLevelUp {
    class_pos: usize,
    hp_gain: i64,
    subclass: Option<(String, String)>,
}

pub struct SheetView {
    doc: SheetDoc,
    /// The campaign's `characters/` dir for first-saves of new sheets.
    characters_dir: Option<PathBuf>,
    /// The SRD corpus for the pickers (plan Task 4.2); `None` disables them.
    corpus: Option<Arc<Corpus>>,
    /// The custom-content library (plan Task 4.3), merged into every picker.
    library: Entity<Library>,
    root: WeakEntity<RootView>,
    section: Section,
    focus_handle: FocusHandle,
    /// Index of the class the +/- keys act on (multiclass editing).
    class_sel: usize,
    /// Row selection inside the active section (reset on section change).
    sel: usize,
    /// Damage type the quick-damage keys cycle through (for resistances).
    damage_type: DamageType,
    field: Option<(FieldTarget, Field)>,
    /// The open SRD picker overlay, if any.
    picker: Option<Entity<Picker>>,
    /// The open level-up overlay (plan Task 5.2).
    levelup: Option<Entity<crate::levelup_view::LevelUpView>>,
    /// The open custom-entry form overlay, if any (plan Task 4.3).
    form: Option<Entity<crate::form::Form>>,
    /// The class-detail popup opened by enter on the Basic tab.
    class_info: Option<Entity<ClassInfoView>>,
    asi: Option<Entity<AsiView>>,
    /// A level-up that granted an ASI, waiting on the feat-or-ASI
    /// decision before anything touches the sheet (see `on_levelup_done`).
    pending_levelup: Option<PendingLevelUp>,
    /// Row whose full description is expanded for reading (enter toggles).
    expanded: Option<(Section, usize)>,
    /// Row armed for deletion by the two-keystroke `D` confirm.
    armed_delete: Option<usize>,
    /// Dice-tray result log, newest first (max 5).
    roll_log: Vec<String>,
    log_scroll: gpui::ScrollHandle,
    /// Meter name of the slot spent by the most recent cast (for `z`).
    last_cast_slot: Option<String>,
    /// The last hit die spent: (class slot, HP healed). `z` on the
    /// Combat hit-die row refunds the die and takes back the heal —
    /// the tooltip promises z restores, and it now does (user bug
    /// 2026-12-13).
    last_hit_die: Option<(usize, i64)>,
    /// Meter name of the grant charge spent most recently (for `z` on
    /// the Features tab, mirroring last_cast_slot; user ask 2026-11-29).
    last_spent_charge: Option<String>,
    blank: Field,
    /// Scroll viewport for the center column's section (user ruling
    /// 2026-11-24: every section tab must scroll at short window heights).
    scroll: gpui::ScrollHandle,
}

impl SheetView {
    pub fn new(
        doc: SheetDoc,
        characters_dir: Option<PathBuf>,
        corpus: Option<Arc<Corpus>>,
        library: Entity<Library>,
        root: WeakEntity<RootView>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            doc,
            characters_dir,
            corpus,
            library,
            root,
            section: Section::Basic,
            focus_handle: cx.focus_handle(),
            class_sel: 0,
            sel: 0,
            damage_type: DamageType::Bludgeoning,
            field: None,
            picker: None,
            levelup: None,
            form: None,
            class_info: None,
            asi: None,
            pending_levelup: None,
            expanded: None,
            armed_delete: None,
            roll_log: Vec::new(),
            log_scroll: gpui::ScrollHandle::new(),
            last_cast_slot: None,
            last_hit_die: None,
            last_spent_charge: None,
            blank: Field::new(""),
            scroll: gpui::ScrollHandle::new(),
        }
    }

    pub fn doc(&self) -> &SheetDoc {
        &self.doc
    }

    /// Replace the whole character in ONE undo snapshot (workshop
    /// Planner commit: the branch build becomes the sheet).
    pub fn replace_character(&mut self, c: blackletter_types::sheet::Character) {
        self.doc.edit(|ch| *ch = c);
    }

    #[allow(dead_code)] // read by tests
    pub fn section(&self) -> Section {
        self.section
    }

    /// Current vertical scroll offset of the center column (negative =
    /// scrolled down). Read by the scroll test.
    #[allow(dead_code)] // read by tests
    pub fn scroll_offset_y(&self) -> f32 {
        self.scroll.offset().y.as_f32()
    }

    fn report(&self, line: impl Into<SharedString>, cx: &mut Context<Self>) {
        let line = line.into();
        let root = self.root.clone();
        cx.defer(move |cx| {
            root.update(cx, |root, cx| root.set_status(line, cx)).ok();
        });
    }

    // ---- mutations: snapshot -> mutate -> notify -> dirty (plan ruling) ----

    /// The wiki entry (kind, name) the selected row refers to, if any.
    /// Features rows carry no kind tag (feat/feature/trait share the list),
    /// so they match by name across kinds.
    fn wiki_row_name(&self) -> Option<(Option<WikiKind>, String)> {
        match self.section {
            // A Basic-tab class row names a class: w opens its wiki
            // entry (user ask: class list -> wiki).
            Section::Basic => self
                .doc
                .character
                .classes
                .classes
                .get(self.class_sel)
                .map(|cl| {
                    let name = match &cl.class {
                        blackletter_types::sheet::class::ClassType::Other(n) => n.clone(),
                        c => format!("{c:?}"),
                    };
                    (Some(WikiKind::Class), name)
                }),
            Section::Spells => self
                .spell_rows()
                .get(self.sel)
                .map(|(n, _)| (Some(WikiKind::Spell), n.clone())),
            // Kind-agnostic: the sheet's inventory mixes plain items and
            // magic items, which are separate wiki kinds.
            Section::Inventory => self
                .doc
                .character
                .inventory
                .0
                .keys()
                .nth(self.sel)
                .map(|n| (None, n.clone())),
            Section::Features => self
                .grant_rows()
                .get(self.sel)
                .map(|(n, _)| (None, n.clone())),
            Section::Companions => {
                let held = self.companion_rows();
                if let Some((index, name)) = held.get(self.sel) {
                    // A monster-backed companion is standing inside a
                    // wiki entry: jump to the block (Imp, Zombie), not
                    // to the companion row's display name. A
                    // formula-backed one (drake, steel defender, the
                    // druid's beasts) has no monster row, so fall back
                    // to a kind-agnostic name search that a campaign
                    // `#monster` note could still answer.
                    use blackletter_types::database::companion::StatBlock;
                    let monster = self.companion_def(index).and_then(|d| match &d.stat_block {
                        StatBlock::Monster(mi) => self
                            .corpus
                            .as_ref()?
                            .monsters
                            .iter()
                            .find(|m| m.index == *mi)
                            .map(|m| m.name.clone()),
                        StatBlock::Own => None,
                    });
                    return Some(match monster {
                        Some(m) => (Some(WikiKind::Monster), m),
                        None => (None, name.clone()),
                    });
                }
                // A cast row names a summoning spell.
                self.companion_cast_rows()
                    .get(self.sel.saturating_sub(held.len()))
                    .map(|(spell, _)| {
                        let name = self
                            .corpus
                            .as_ref()
                            .and_then(|c| c.spell(spell))
                            .map_or_else(|| spell.clone(), |s| s.name.clone());
                        (Some(WikiKind::Spell), name)
                    })
            }
            Section::Conditions => {
                let customs: Vec<String> = self
                    .doc
                    .character
                    .conditions
                    .conditions
                    .iter()
                    .filter(|c| matches!(c.kind, ConditionKind::Custom(_)))
                    .map(|c| c.kind.to_string())
                    .collect();
                if self.sel < customs.len() {
                    Some((Some(WikiKind::Condition), customs[self.sel].clone()))
                } else {
                    Self::KIND_ROWS
                        .get(self.sel - customs.len())
                        .map(|k| (Some(WikiKind::Condition), k.to_string()))
                }
            }
            _ => None,
        }
    }

    /// Character name for the root status bar.
    pub fn character_name(&self) -> String {
        self.doc.character.name.clone()
    }

    fn on_wiki_lookup(&mut self, _: &WikiLookUp, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, name)) = self.wiki_row_name() else {
            self.report("nothing to look up on this row", cx);
            return;
        };
        let root = self.root.clone();
        // build_wiki mutates root, but root is NOT on the update stack
        // here (this handler runs inside the sheet's update), so it's safe.
        let Ok(Some(wiki)) = root.update(cx, |root, cx| root.build_wiki(cx)) else {
            return; // build_wiki reported why to the status bar
        };
        // open_by_name -> sync_detail reads root AND this sheet for the
        // known-badge; both are on the stack right now (crash 2026-12-01:
        // "cannot read RootView while it is already being updated").
        // Defer the jump until the stack unwinds — same trick
        // RootView::render uses for note_sheet.
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            // The sheet tab becomes a jump-list mark BEFORE the entry
            // push, so ctrl-o from the wiki hops back to the sheet.
            wiki.update(cx, |view, _cx| view.push_sheet_mark());
            let found = wiki.update(cx, |view, cx| view.open_by_name(kind, &name, cx));
            if !found {
                let _ = me.update(cx, |sheet, cx| {
                    sheet.report(format!("wiki has no entry matching {name}"), cx);
                });
                return;
            }
            // active_window() is focus-based and None in headless tests;
            // scan the window list for the RootView window instead.
            let win = cx
                .windows()
                .into_iter()
                .find_map(|w| w.downcast::<crate::root::RootView>());
            if let Some(win) = win {
                let _ = win.update(cx, |root, window, cx| {
                    root.set_mode(crate::root::Mode::Wiki, window, cx);
                });
            }
        });
    }

    fn on_next_section(&mut self, _: &NextSection, _: &mut Window, cx: &mut Context<Self>) {
        self.section = self.section.next();
        self.sel = 0;
        self.armed_delete = None;
        // Top strategy (not minimal-scroll): the stale child_bounds from
        // the outgoing section make a FirstVisible pass a no-op.
        self.scroll.scroll_to_top_of_item(0);
        cx.notify();
    }

    fn on_prev_section(&mut self, _: &PrevSection, _: &mut Window, cx: &mut Context<Self>) {
        self.section = self.section.prev();
        self.sel = 0;
        self.armed_delete = None;
        self.scroll.scroll_to_top_of_item(0);
        cx.notify();
    }

    /// Number of selectable rows in the active section.
    fn rows(&self) -> usize {
        match self.section {
            Section::Basic => self.doc.character.classes.classes.len(),
            Section::Abilities => 6,
            Section::Skills => 30,
            Section::Combat => COMBAT_ROWS,
            Section::Spells => self.spell_rows().len(),
            Section::Conditions => self.condition_rows(),
            Section::Inventory => self.doc.character.inventory.0.len() + 1,
            Section::Purse => self.purse_rows(),
            Section::Companions => self.companion_rows().len() + self.companion_cast_rows().len(),
            Section::Features => self.grant_rows().len(),
            _ => 0,
        }
    }

    fn on_select_class_up(&mut self, _: &SelectClassUp, _: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Basic => self.class_sel = self.class_sel.saturating_sub(1),
            _ => self.sel = self.sel.saturating_sub(1),
        }
        self.scroll_sel_into_view();
        cx.notify();
    }

    fn on_select_class_down(
        &mut self,
        _: &SelectClassDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.section {
            Section::Basic => {
                let n = self.doc.character.classes.classes.len();
                if n > 0 {
                    self.class_sel = (self.class_sel + 1).min(n - 1);
                }
            }
            _ => {
                let n = self.rows();
                if n > 0 {
                    self.sel = (self.sel + 1).min(n - 1);
                }
            }
        }
        self.scroll_sel_into_view();
        cx.notify();
    }

    // ---- dice tray (Task 3.3) ----

    fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.undo() {
            self.report("undo", cx);
        }
        cx.notify();
    }

    fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.redo() {
            self.report("redo", cx);
        }
        cx.notify();
    }

    fn on_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        match self.characters_dir.clone() {
            Some(dir) => match self.doc.save_to_dir(&dir) {
                Ok(Some(p)) => self.report(
                    format!(
                        "saved {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    cx,
                ),
                Ok(None) => self.report("nothing to save", cx),
                Err(e) => self.report(format!("save failed: {e}"), cx),
            },
            None => self.report("no campaign open (ctrl-O)", cx),
        }
    }

    /// Autosave hook: write if dirty and a campaign dir is known.
    pub fn save_if_dirty(&mut self) -> bool {
        if !self.doc.dirty {
            return false;
        }
        let Some(dir) = self.characters_dir.clone() else {
            return false;
        };
        self.doc.save_to_dir(&dir).is_ok_and(|p| p.is_some())
    }

    // ---- rendering ----
}
impl FieldOwner for SheetView {
    fn field(&self) -> &Field {
        self.field.as_ref().map_or(&self.blank, |(_, f)| f)
    }

    fn field_mut(&mut self) -> &mut Field {
        match &mut self.field {
            Some((_, f)) => f,
            None => &mut self.blank,
        }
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

impl gpui::EntityInputHandler for SheetView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (_, f) = self.field.as_ref()?;
        let (text, used) = f.text_in_utf16(range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        Some(self.field.as_ref()?.1.caret_selection())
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
        if let Some((_, f)) = self.field.as_mut() {
            f.replace_utf16(range_utf16, new_text);
            cx.notify();
        }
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

impl Focusable for SheetView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// `$after` hook for `field_key_actions!`: cut/paste change the text, but
/// sheet fields only commit on submit, so there is nothing to recompute.
pub fn after_sheet_field_change(_v: &mut SheetView, _cx: &mut Context<SheetView>) {}

/// Constructor used by the root view.
pub fn build(
    doc: SheetDoc,
    characters_dir: Option<PathBuf>,
    corpus: Option<Arc<Corpus>>,
    library: Entity<Library>,
    root: WeakEntity<RootView>,
    cx: &mut Context<RootView>,
) -> Entity<SheetView> {
    cx.new(|cx| SheetView::new(doc, characters_dir, corpus, library, root, cx))
}
