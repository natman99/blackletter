//! Sheet mode: the editable character document + three-column layout.
//!
//! Layout (plan Task 3.1): left = section nav, center = the section form,
//! right = an always-visible summary card. The view never recomputes
//! modifiers — every number on screen comes from the engine's derived
//! getters (`armor_class_total()`, `skill_check()`, `passive_senses()`, …).

mod doc;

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

    fn open_roll_field(&mut self, kind: RollKind, cx: &mut Context<Self>) {
        let prompt = match kind {
            RollKind::Attack => "attack — [a]dv [d]is enter to roll",
            RollKind::Save => "save: str dex con int wis cha [a/d]",
            RollKind::Check => "check: skill name [a/d]",
            RollKind::Damage => "damage: e.g. 2d6+3 fire",
        };
        self.field = Some((FieldTarget::Roll(kind), Field::new("")));
        self.report(prompt, cx);
    }

    fn on_tray_attack(&mut self, _: &TrayAttack, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.field = Some((FieldTarget::PurseAdd, Field::new("")));
            self.report(
                "add coins — '50', '15g 5s', or '2p 4g 30cp' (ledger note after ;)",
                cx,
            );
            cx.notify();
            return;
        }
        self.open_roll_field(RollKind::Attack, cx);
    }

    fn on_tray_save(&mut self, _: &TraySave, _: &mut Window, cx: &mut Context<Self>) {
        self.open_roll_field(RollKind::Save, cx);
    }

    fn on_tray_check(&mut self, _: &TrayCheck, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.consolidate_purse(cx);
            cx.notify();
            return;
        }
        self.open_roll_field(RollKind::Check, cx);
    }

    fn on_tray_damage(&mut self, _: &TrayDamage, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.field = Some((FieldTarget::PurseSpend, Field::new("")));
            self.report(
                "spend — '50' (selected coin) or '15g 5s'; breaks change as needed",
                cx,
            );
            cx.notify();
            return;
        }
        self.open_roll_field(RollKind::Damage, cx);
    }

    /// Pull a trailing advantage token ("a"/"adv"/"d"/"dis") out of the
    /// prompt text.
    fn take_advantage(tokens: &mut Vec<String>) -> Advantage {
        if let Some(last) = tokens.last() {
            match last.as_str() {
                "a" | "adv" | "advantage" => {
                    tokens.pop();
                    return Advantage::Advantage;
                }
                "d" | "dis" | "disadv" | "disadvantage" => {
                    tokens.pop();
                    return Advantage::Disadvantage;
                }
                _ => {}
            }
        }
        Advantage::Normal
    }

    fn log_roll(&mut self, line: String, cx: &mut Context<Self>) {
        // Chronological order; the bottom log auto-scrolls to the newest.
        self.roll_log.push(line.clone());
        if self.roll_log.len() > 50 {
            self.roll_log.remove(0);
        }
        self.log_scroll.scroll_to_bottom();
        self.report(line, cx);
    }

    fn outcome_line(kind: &str, bonus: i64, out: &blackletter_types::RollOutcome) -> String {
        let adv = match out.advantage {
            Advantage::Normal => String::new(),
            Advantage::Advantage => " (adv)".to_string(),
            Advantage::Disadvantage => " (dis)".to_string(),
        };
        let nat = out
            .result
            .natural
            .map(|n| format!(" d20 {n}"))
            .unwrap_or_default();
        let crit = if out.result.is_critical_hit() {
            " CRIT!"
        } else {
            ""
        };
        let auto = if out.auto_failed { " AUTO-FAIL" } else { "" };
        format!(
            "{kind} {bonus:+}: {}{nat}{adv}{auto}{crit}",
            out.result.total
        )
    }

    fn commit_roll(&mut self, kind: RollKind, text: &str, cx: &mut Context<Self>) {
        let mut tokens: Vec<String> = text.split_whitespace().map(|t| t.to_lowercase()).collect();
        let adv = Self::take_advantage(&mut tokens);
        let rng = &mut rand::rng();
        let line = match kind {
            RollKind::Attack => {
                let out = self.doc.character.roll_attack(rng, adv);
                Self::outcome_line("attack", out.bonus, &out)
            }
            RollKind::Save => {
                let Some(tok) = tokens.first() else {
                    self.report("save needs str dex con int wis cha", cx);
                    return;
                };
                let score = match tok.as_str() {
                    t if t.starts_with("st") => Score::Str,
                    t if t.starts_with("de") => Score::Dex,
                    t if t.starts_with("co") => Score::Con,
                    t if t.starts_with("in") => Score::Int,
                    t if t.starts_with("wi") => Score::Wis,
                    t if t.starts_with("ch") => Score::Cha,
                    _ => {
                        self.report("unknown save — str dex con int wis cha", cx);
                        return;
                    }
                };
                let out = self.doc.character.roll_save(rng, score, adv);
                Self::outcome_line(&format!("{score} save"), out.bonus, &out)
            }
            RollKind::Check => {
                let Some(tok) = tokens.first() else {
                    self.report("check needs a skill name", cx);
                    return;
                };
                let Some((i, _)) = Skill::ALL_STR
                    .iter()
                    .enumerate()
                    .find(|&(_, s)| s.starts_with(tok.as_str()))
                else {
                    self.report("unknown skill", cx);
                    return;
                };
                let skill = Skill::ALL[i];
                let out = self.doc.character.roll_check(rng, &skill, adv);
                Self::outcome_line(&format!("{skill} check"), out.bonus, &out)
            }
            RollKind::Damage => {
                let Some(expr) = tokens.first() else {
                    self.report("damage needs an expression, e.g. 2d6+3", cx);
                    return;
                };
                let Ok(roll) = expr.parse::<blackletter_types::roll::Roll>() else {
                    self.report("could not parse dice expression", cx);
                    return;
                };
                let kind_tok = tokens.get(1).map(String::as_str);
                let dtype = match kind_tok.unwrap_or("") {
                    t if t.starts_with("ac") => Some(DamageType::Acid),
                    t if t.starts_with("bl") => Some(DamageType::Bludgeoning),
                    t if t.starts_with("co") => Some(DamageType::Cold),
                    t if t.starts_with("fi") => Some(DamageType::Fire),
                    t if t.starts_with("fo") => Some(DamageType::Force),
                    t if t.starts_with("li") => Some(DamageType::Lightning),
                    t if t.starts_with("ne") => Some(DamageType::Necrotic),
                    t if t.starts_with("pi") => Some(DamageType::Piercing),
                    t if t.starts_with("po") => Some(DamageType::Poison),
                    t if t.starts_with("ps") => Some(DamageType::Psychic),
                    t if t.starts_with("ra") => Some(DamageType::Radiant),
                    t if t.starts_with("sl") => Some(DamageType::Slashing),
                    t if t.starts_with("th") => Some(DamageType::Thunder),
                    _ => None,
                };
                let result = roll.roll(rng, None);
                let raw = result.total;
                match dtype {
                    Some(dt) => {
                        let after = self.doc.character.apply_resistance(dt, false, raw);
                        let verb = match after.cmp(&raw) {
                            std::cmp::Ordering::Less => "resisted",
                            std::cmp::Ordering::Greater => "vulnerable",
                            std::cmp::Ordering::Equal => "no effect",
                        };
                        format!("{expr} {dt:?}: {raw} -> {after} ({verb})")
                    }
                    None => format!("{expr}: {raw}"),
                }
            }
        };
        self.log_roll(line, cx);
    }

    fn on_level_up(&mut self, _: &LevelUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.levelup.is_some() || self.picker.is_some() || self.form.is_some() {
            return;
        }
        // User ruling 2026-11-29: a level-up only happens through the
        // level-up screen, and only for the class selected on the Basic
        // tab — where that selection is visible. Everywhere else `+`
        // means the section-local increment (scores, quantities,
        // durations, row values), never a hidden level bump.
        match self.section {
            Section::Basic => {}
            Section::Abilities
            | Section::Combat
            | Section::Inventory
            | Section::Purse
            | Section::Companions
            | Section::Conditions => {
                self.on_adjust(1, cx);
                return;
            }
            _ => {
                self.report("+ does nothing on this tab ([ ] to switch)", cx);
                return;
            }
        }
        // No corpus means no level rows to drive the flow: fall back to
        // the quick +1 bump so the key never becomes a dead end.
        let Some(corpus) = self.corpus.clone() else {
            self.on_adjust(1, cx);
            return;
        };
        let Some((plan, _con)) = crate::levelup_view::LevelUpView::plan_for(
            &corpus,
            &self.doc.character,
            self.class_sel,
        ) else {
            self.report(
                "no level-up available (level 20, or class not in corpus)",
                cx,
            );
            return;
        };
        let cl = &self.doc.character.classes.classes[self.class_sel];
        let label = format!("{} {}", cl.class, cl.get_level());
        let sheet = cx.entity().downgrade();
        let view = cx.new(|cx| {
            crate::levelup_view::LevelUpView::new(
                plan,
                label,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_levelup_done(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.levelup = Some(view.clone());
        window.focus(&view.read(cx).focus_handle(cx), cx);
        self.report("level up: follow the steps (enter next, esc cancel)", cx);
        cx.notify();
    }

    /// The level-up overlay's answer. When the level grants an ASI the
    /// sheet is NOT touched yet: the feat picker (leading with the ASI
    /// row, which opens the ASI menu) must resolve the feat-or-ASI
    /// decision first — cancelling that chain cancels the whole
    /// level-up, so a character can never end up with an unspent ASI.
    /// Without an ASI the level applies in one undo snapshot.
    fn on_levelup_done(
        &mut self,
        outcome: crate::levelup_view::LevelUpOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Focus back BEFORE releasing the overlay entity (gpui clears
        // window focus after the update frame when the focused entity
        // is dropped mid-frame).
        window.focus(&self.focus_handle, cx);
        self.levelup = None;
        let crate::levelup_view::LevelUpOutcome::Apply {
            hp_gain,
            subclass,
            asi_granted,
        } = outcome
        else {
            self.report("level-up cancelled", cx);
            cx.notify();
            return;
        };
        self.pending_levelup = Some(PendingLevelUp {
            class_pos: self.class_sel,
            hp_gain,
            subclass,
        });
        if asi_granted {
            self.open_levelup_feat_picker(window, cx);
            cx.notify();
            return;
        }
        self.finish_level_up(None, &[], cx);
    }

    /// The chained feat picker for a level-up that granted an ASI. It
    /// leads with the synthetic ASI row; cancelling it cancels the
    /// whole level-up (the sheet has not been touched yet).
    fn open_levelup_feat_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.pending_levelup = None;
            self.report("SRD corpus not found — level-up aborted", cx);
            return;
        };
        let lib = self.library.read(cx).clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::new(
                crate::picker::PickKind::Feat,
                corpus,
                Some(&lib),
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_levelup_feat_pick(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        picker.update(cx, |p, _| p.add_asi_row());
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            "level up: pick a feat or the ASI row (esc cancels the level-up)",
            cx,
        );
        cx.notify();
    }

    fn on_levelup_feat_pick(
        &mut self,
        outcome: PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            PickerOutcome::Chosen(index) if index == "asi" => {
                // The synthetic ASI row: swap the feat picker for the
                // ASI menu (budget of 2, PHB rules).
                self.open_levelup_asi_menu(2, window, cx);
            }
            PickerOutcome::Chosen(index) => self.finish_level_up(Some(&index), &[], cx),
            PickerOutcome::Cancelled => {
                self.pending_levelup = None;
                self.report("level-up cancelled (the ASI/feat decision is required)", cx);
            }
        }
        cx.notify();
    }

    /// ASI menu chained from a level-up's feat picker. Its answer
    /// completes (or cancels) the pending level-up.
    fn open_levelup_asi_menu(&mut self, budget: i64, window: &mut Window, cx: &mut Context<Self>) {
        let scores = self.doc.character.ability_scores.clone();
        // Racial/trait bumps live in the grant layer, not in
        // ability_scores; the menu needs them for both its display and
        // its 20 cap (see AsiView::new).
        let mods = self.doc.character.modifiers();
        let bonus = std::array::from_fn(|i| mods.score_bonus(Score::ALL[i]));
        let sheet = cx.entity().downgrade();
        let view = cx.new(|cx| {
            crate::asi_view::AsiView::new(
                &scores,
                bonus,
                budget,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_levelup_asi_done(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.asi = Some(view.clone());
        let fh = view.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        self.report(
            "ASI: j/k score, h/l bump, enter applies, esc cancels the level-up",
            cx,
        );
        cx.notify();
    }

    fn on_levelup_asi_done(
        &mut self,
        outcome: AsiOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.asi = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            AsiOutcome::Apply(deltas) => self.finish_level_up(None, &deltas, cx),
            AsiOutcome::Cancelled => {
                self.pending_levelup = None;
                self.report("level-up cancelled (ASI not spent)", cx);
            }
        }
        cx.notify();
    }

    /// Commit the pending level-up in ONE undo snapshot: level, HP,
    /// subclass, class grants, PB/slot resync, plus the feat OR the ASI
    /// distribution. Any failure (bad class slot, duplicate feat)
    /// aborts the whole thing — the sheet stays untouched.
    fn finish_level_up(
        &mut self,
        feat_index: Option<&str>,
        asi: &[(Score, i64)],
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_levelup.take() else {
            return;
        };
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — level-up aborted", cx);
            return;
        };
        let class_pos = pending.class_pos;
        let sub = pending.subclass.clone();
        let feat_index = feat_index.map(ToString::to_string);
        let asi = asi.to_vec();
        let mut missing_spells: Vec<String> = Vec::new();
        let res = self.doc.try_edit(|c| {
            let plan = crate::levelup_view::LevelUpView::plan_for(&corpus, c, class_pos)
                .ok_or(())?
                .0;
            if !c.apply_level_up(
                class_pos,
                &plan,
                pending.hp_gain,
                &asi,
                sub.as_ref().map(|(i, n)| (i.as_str(), n.as_str())),
            ) {
                return Err(());
            }
            if let Some((i, _)) = &sub {
                c.grant_subclass_features(class_pos, &corpus, &plan.class_index, i, plan.new_level);
                if let Err(m) = c.grant_subclass_spells(&corpus, i, plan.new_level) {
                    missing_spells = m;
                }
            } else {
                let sub_idx = c
                    .classes
                    .classes
                    .get(class_pos)
                    .map(|cls| cls.subclass.clone())
                    .unwrap_or_default();
                if !sub_idx.is_empty() {
                    // Subclass features land at EVERY level once chosen
                    // (champion's Improved Critical at 15 lives on a
                    // subclass Levels row, not the pick level).
                    c.grant_subclass_features(
                        class_pos,
                        &corpus,
                        &plan.class_index,
                        &sub_idx,
                        plan.new_level,
                    );
                    if let Err(m) = c.grant_subclass_spells(&corpus, &sub_idx, plan.new_level) {
                        missing_spells = m;
                    }
                }
            }
            if let Some(idx) = &feat_index {
                let db = corpus.feats.iter().find(|f| f.index == *idx).ok_or(())?;
                let feat = blackletter_types::sheet::feat::Feat::try_from_database(db.clone());
                if c.has_grant(&feat.name) {
                    return Err(());
                }
                c.add_feat(feat.clone());
                // Provenance: the ledger records the feat swap too, so
                // a level-down revokes it alongside the level.
                c.tag_level_feat(class_pos, plan.new_level, &feat.name);
            }
            // Racial trait spell prereqs are CHARACTER levels (infernal
            // legacy at 3/5, drow magic at 3/5): the batch executor
            // re-runs this pass per level; the interactive path must
            // too, or tieflings never learn hellish rebuke.
            blackletter_types::build::refresh_racial_trait_grants(&corpus, c);
            // Companions ride the same per-level refresh as trait grants
            // (the batch executor hard-errors on an unresolvable
            // definition row; the pack check validates the GUI's layers).
            let _ = blackletter_types::build::refresh_companions(&corpus, c);
            // Feature-granted spell entries (Pact of the Chain's find
            // familiar) ride the same per-level refresh.
            blackletter_types::build::refresh_feature_spell_grants(&corpus, c);
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            c.sync_health_bonuses();
            Ok(())
        });
        match &res {
            Ok(()) => {
                let c = &self.doc.character;
                let cl = &c.classes.classes[class_pos];
                self.report(
                    format!(
                        "{} is level {} (+{} HP, PB {})",
                        cl.class,
                        cl.get_level(),
                        pending.hp_gain,
                        c.skills.proficiency_bonus
                    ),
                    cx,
                );
            }
            Err(_) => self.report(
                "level-up not applied (feat already granted or plan failed)",
                cx,
            ),
        }
        if !missing_spells.is_empty() {
            self.report(
                format!(
                    "expanded spells missing from the corpus: {}",
                    missing_spells.join(", ")
                ),
                cx,
            );
        }
        cx.notify();
    }

    /// Multiclass: add a second class at level 1 (plan Task 5.2). The
    /// class picker's answer is gated by the SRD multiclass prerequisite
    /// table at pick time; PHB grants only the reduced proficiency set
    /// and the class's level-1 features (no skills, no equipment).
    fn on_add_class(&mut self, _: &AddClass, window: &mut Window, cx: &mut Context<Self>) {
        if self.levelup.is_some() || self.picker.is_some() || self.form.is_some() {
            return;
        }
        if self.section == Section::Companions {
            self.companion_count(1, cx);
            cx.notify();
            return;
        }
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — pickers disabled", cx);
            return;
        };
        let lib = self.library.read(cx).clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::new(
                crate::picker::PickKind::Class,
                corpus,
                Some(&lib),
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_add_class_pick(outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            "add class: type to filter, enter picks (prerequisites checked)",
            cx,
        );
        cx.notify();
    }

    fn on_add_class_pick(
        &mut self,
        outcome: crate::picker::PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Focus back BEFORE releasing the picker entity (gpui drop rule).
        window.focus(&self.focus_handle, cx);
        self.picker = None;
        let crate::picker::PickerOutcome::Chosen(index) = outcome else {
            self.report("add class cancelled", cx);
            cx.notify();
            return;
        };
        self.add_multiclass(&index, cx);
        cx.notify();
    }

    fn add_multiclass(&mut self, class_index: &str, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let Some(db) = corpus.class(class_index) else {
            self.report("corpus class vanished", cx);
            return;
        };
        if !blackletter_types::sheet::levelup::meets_multiclass_prerequisites(
            &self.doc.character.effective_scores(),
            class_index,
            db.multi_classing.as_ref(),
        ) {
            let need: Vec<String> = db
                .multi_classing
                .as_ref()
                .map(|mc| {
                    mc.prerequisites
                        .iter()
                        .map(|p| format!("{} {}", p.ability_score.index, p.minimum_score))
                        .collect()
                })
                .unwrap_or_default();
            self.report(
                format!(
                    "{class_index} needs {} — multiclass prerequisite not met",
                    if need.is_empty() {
                        "the class rule".to_string()
                    } else {
                        need.join(" and ")
                    }
                ),
                cx,
            );
            return;
        }
        let res = self.doc.try_edit(|c| {
            let fresh = blackletter_types::sheet::class::Class::try_from_database(db);
            if c.classes.classes.iter().any(|cl| cl.class == fresh.class) {
                anyhow::bail!("{class_index} is already in the class stack");
            }
            // Level-1 HP rule for the new class: full die + CON mod.
            let hp = i64::from(fresh.hit_dice.max()) + c.effective_scores().con.modifier();
            c.classes.classes.push(fresh);
            c.health.max += hp;
            c.health.current += hp;
            // REDUCED multiclass proficiencies only (Wiki/03:87); PHB
            // grants no skill proficiencies or equipment to a new class.
            if let Some(mc) = &db.multi_classing {
                c.gain_multiclass_proficiencies(mc);
            }
            for f in corpus.level_features(class_index, 1) {
                if !c.has_grant(&f.name) {
                    let effects = blackletter_types::sheet::feature::charge_meter(
                        &f.name,
                        &f.desc.join("\n"),
                    )
                    .map_or_else(Vec::new, |m| {
                        vec![blackletter_types::feature::Effect::Meter(m)]
                    });
                    c.add_feature(blackletter_types::feature::Feature {
                        roll_triggers: Vec::new(),
                        name: f.name.clone(),
                        source: Some(blackletter_types::sheet::source::Source::Single(
                            "SRD (2014)".into(),
                        )),
                        effects,
                    });
                }
            }
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            c.sync_health_bonuses();
            Ok(())
        });
        match &res {
            Ok(()) => {
                let c = &self.doc.character;
                let pos = c.classes.classes.len() - 1;
                let cl = &c.classes.classes[pos];
                self.class_sel = pos;
                let mut note = format!(
                    "{} {} added (total {}, PB {})",
                    cl.class,
                    cl.get_level(),
                    c.classes.total_level(),
                    c.skills.proficiency_bonus
                );
                if corpus
                    .class(class_index)
                    .is_some_and(|d| d.spellcasting.is_some())
                {
                    note.push_str(" — spell slots resynced");
                }
                self.report(note, cx);
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    fn on_level_down(&mut self, _: &LevelDown, _: &mut Window, cx: &mut Context<Self>) {
        self.on_adjust(-1, cx);
    }

    /// `+`/`-` is section-aware: class level in Basic, ability score in
    /// Abilities, exhaustion in Combat.
    fn on_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        match self.section {
            Section::Basic => self.change_level(delta, cx),
            Section::Companions => self.companion_adjust(delta, cx),
            Section::Abilities => {
                let idx = self.sel.min(5);
                let _ = self.doc.try_edit(|c| {
                    let mut scores = [
                        &mut c.ability_scores.str,
                        &mut c.ability_scores.dex,
                        &mut c.ability_scores.con,
                        &mut c.ability_scores.int,
                        &mut c.ability_scores.wis,
                        &mut c.ability_scores.cha,
                    ];
                    let s = &mut scores[idx];
                    s.base = (s.base + delta).clamp(1, 30);
                    Ok::<_, ()>(Some(()))
                });
                cx.notify();
            }
            Section::Combat => self.combat_adjust(delta, cx),
            Section::Inventory => self.item_adjust(delta, cx),
            Section::Purse => self.purse_adjust(delta, cx),
            Section::Conditions => self.adjust_condition_duration(delta, cx),
            _ => {}
        }
    }

    fn change_level(&mut self, delta: i64, cx: &mut Context<Self>) {
        let corpus = self.corpus.clone();
        let changed = self.doc.try_edit(|c| {
            let Some(class) = c.classes.classes.get_mut(self.class_sel) else {
                return Err(());
            };
            let next = class.level.0 + delta;
            if !(1..=20).contains(&next) {
                return Err(());
            }
            class.level.0 = next;
            // Level-down provenance: the ledger says exactly what the
            // level being left gave (HP, features, ASI bumps, swap
            // feat) — revoke all of it. No entry (pre-ledger sheet or
            // a level granted outside the flow) revokes nothing but is
            // reported honestly.
            let revoked = if delta < 0 {
                c.revoke_level_grants(self.class_sel, next + 1)
            } else {
                None
            };
            // Peeling below the archetype level must un-pick the
            // subclass: the ledger revoked its features, but a stale
            // subclass string left on the class entry suppressed the
            // level-up overlay's archetype step forever after (live
            // repro 2026-12-12: fighter 3 → `-` → `+` skipped the
            // martial archetype pick).
            if delta < 0
                && let Some(corpus) = &corpus
                && let Some(cl) = c.classes.classes.get(self.class_sel)
                && !cl.subclass.is_empty()
            {
                let below_archetype = corpus
                    .levels_for(&cl.class.index().to_string(), Some(&cl.subclass))
                    .first()
                    .is_some_and(|l| i64::from(l.level) > next);
                if below_archetype {
                    c.classes.classes[self.class_sel].subclass = String::new();
                }
            }
            c.sync_proficiency_bonus();
            c.sync_spell_slots();
            Ok(revoked)
        });
        match changed {
            Ok(Some(grant)) => {
                let c = &self.doc.character;
                let name = c.classes.classes[self.class_sel].class.to_string();
                let lvl = c.classes.classes[self.class_sel].level.0;
                let mut parts: Vec<String> = vec![format!("HP -{}", grant.hp)];
                parts.extend(grant.deltas.iter().map(|(s, n)| format!("{s:?} -{n}")));
                for f in grant
                    .feature_names
                    .iter()
                    .chain(&grant.subclass_feature_names)
                {
                    parts.push(format!("feature {f}"));
                }
                if let Some(f) = &grant.feat {
                    parts.push(format!("feat {f}"));
                }
                self.report(
                    format!(
                        "{name} is level {lvl} (PB {}; revoked: {})",
                        c.skills.proficiency_bonus,
                        parts.join(", ")
                    ),
                    cx,
                );
            }
            Ok(None) => {
                let c = &self.doc.character;
                let name = c.classes.classes[self.class_sel].class.to_string();
                let lvl = c.classes.classes[self.class_sel].level.0;
                self.report(
                    format!("{name} is level {lvl} (PB {})", c.skills.proficiency_bonus),
                    cx,
                );
            }
            Err(()) => self.report("level unchanged (bounds 1-20, or no class)", cx),
        }
        cx.notify();
    }

    // ---- combat: damage/heal/rest/death saves (engine is the source) ----

    fn on_quick_damage(&mut self, _: &QuickDamage, _: &mut Window, cx: &mut Context<Self>) {
        self.field = Some((FieldTarget::Amount(true), Field::new("")));
        self.report(
            format!(
                "damage amount (type: {:?}) — enter applies",
                self.damage_type,
            ),
            cx,
        );
        cx.notify();
    }

    /// Heal is the mirror of QuickDamage (`f`, plan ask 2026-11-24): the
    /// Combat section's space-on-HP heal existed but was undiscoverable.
    fn on_quick_heal(&mut self, _: &QuickHeal, _: &mut Window, cx: &mut Context<Self>) {
        self.field = Some((FieldTarget::Amount(false), Field::new("")));
        self.report("heal amount — enter applies", cx);
        cx.notify();
    }

    /// Restore the spell slot spent by the most recent cast (plan ask
    /// 2026-11-24: accidents happen, ctrl-z is too blunt an undo).
    fn on_restore_slot(&mut self, _: &RestoreSlot, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Companions {
            self.companion_restore_meter(cx);
            cx.notify();
            return;
        }
        // Combat, hit-die row (index 8): z refunds the last die spent
        // — the die goes back and the heal it granted comes off. The
        // tooltip has always promised this; it never worked (user bug
        // 2026-12-13).
        if self.section == Section::Combat && self.sel == 8 {
            self.restore_hit_die(cx);
            cx.notify();
            return;
        }
        // Spells section: z restores one slot from the level section
        // the cursor sits in, not whatever was cast last (user bug
        // 2026-12-13). The cursor's spell row names a level; the
        // slot meter for that level takes the refund.
        if self.section == Section::Spells
            && let Some((_, level)) = self.spell_rows().get(self.sel).cloned()
            && level > 0
        {
            self.restore_slot_of_level(level, cx);
            cx.notify();
            return;
        }
        let from_cast = self.last_cast_slot.is_some();
        let Some(name) = self
            .last_cast_slot
            .clone()
            .or_else(|| self.last_spent_charge.clone())
        else {
            self.report(
                "nothing to restore — z undoes the last cast or charge spent",
                cx,
            );
            cx.notify();
            return;
        };
        let res = self.doc.try_edit(|c| {
            let m = c
                .meters
                .meters
                .get_mut(&name)
                .ok_or_else(|| anyhow::anyhow!("slot meter vanished"))?;
            if m.spent == 0 {
                anyhow::bail!("{name} has no spent slot to restore");
            }
            m.restore();
            Ok(())
        });
        match &res {
            Ok(()) => {
                if from_cast {
                    self.last_cast_slot = None;
                } else {
                    self.last_spent_charge = None;
                }
                let m = &self.doc.character.meters.meters[&name];
                self.report(
                    format!(
                        "{name} restored ({}/{} left)",
                        m.slot_number - m.spent,
                        m.slot_number
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
        cx.notify();
    }

    /// z on the Combat hit-die row: refund the last die spent and
    /// take back the HP it healed (clamped at 1 HP — a refund never
    /// kills).
    fn restore_hit_die(&mut self, cx: &mut Context<Self>) {
        let Some((idx, healed)) = self.last_hit_die else {
            self.report("no hit die spent to undo", cx);
            return;
        };
        let res: Result<(), anyhow::Error> = self.doc.try_edit(|c| {
            let cl = c
                .classes
                .classes
                .get_mut(idx)
                .ok_or_else(|| anyhow::anyhow!("class vanished"))?;
            if cl.healing_die_remaining >= cl.max_healing_die {
                anyhow::bail!("all hit dice already back");
            }
            cl.healing_die_remaining += 1;
            c.health.current = (c.health.current - healed).max(1);
            Ok(())
        });
        match res {
            Ok(()) => {
                self.last_hit_die = None;
                let c = &self.doc.character;
                self.report(
                    format!(
                        "hit die refunded ({}/{} left), heal undone — {} HP",
                        c.classes.classes[idx].healing_die_remaining,
                        c.classes.classes[idx].max_healing_die,
                        c.health.current
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    /// z in the Spells section: restore one spent slot of the level
    /// the cursor's row belongs to (spell_slot_L first, then
    /// pact_slot_L — the same preference a cast drains).
    fn restore_slot_of_level(&mut self, level: i64, cx: &mut Context<Self>) {
        let name = ["spell_slot_", "pact_slot_"]
            .iter()
            .map(|p| format!("{p}{level}"))
            .find(|n| {
                self.doc
                    .character
                    .meters
                    .meters
                    .get(n)
                    .is_some_and(|m| m.spent > 0)
            });
        let Some(name) = name else {
            self.report(format!("no spent L{level} slot to restore"), cx);
            return;
        };
        let res: Result<(), anyhow::Error> = self.doc.try_edit(|c| {
            let m = c
                .meters
                .meters
                .get_mut(&name)
                .ok_or_else(|| anyhow::anyhow!("slot meter vanished"))?;
            m.restore();
            Ok(())
        });
        match res {
            Ok(()) => {
                let m = &self.doc.character.meters.meters[&name];
                self.report(
                    format!(
                        "{name} restored ({}/{} left)",
                        m.slot_number - m.spent,
                        m.slot_number
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    fn on_cycle_damage_type(
        &mut self,
        _: &CycleDamageType,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section == Section::Spells {
            self.cast_spell(cx);
            return;
        }
        if self.section == Section::Companions {
            self.companion_cycle_choice(false, cx);
            return;
        }
        if self.section == Section::Conditions {
            self.doc.edit(|c| c.tick_conditions());
            self.report("durations ticked; expired conditions removed", cx);
            cx.notify();
            return;
        }
        let all = DamageType::ALL;
        let i = all.iter().position(|d| *d == self.damage_type).unwrap_or(0);
        self.damage_type = all[(i + 1) % all.len()];
        self.report(format!("damage type: {:?}", self.damage_type), cx);
        cx.notify();
    }

    fn apply_damage(&mut self, amount: i64, cx: &mut Context<Self>) {
        let kind = self.damage_type;
        let outcome = self.doc.try_edit(|c| {
            if c.health.current == 0 {
                c.damage_while_down(amount, false);
                return Ok::<_, ()>(None);
            }
            let mut dealt = c.apply_resistance(kind, true, amount);
            if c.check_instant_death(dealt) {
                return Ok(Some((dealt, None)));
            }
            // apply damage to temp HP first
            if c.health.bonus > 0 {
                if c.health.bonus > dealt {
                    c.health.bonus = c.health.bonus - dealt;
                    dealt = 0;
                } else {
                    dealt = dealt - c.health.bonus;
                    c.health.bonus = 0;
                }
            }
            c.health.current = (c.health.current - dealt).max(0);
            let conc = c
                .concentration_save(&mut rand::rng(), dealt)
                .map(|s| (s.spell_name, s.broken));
            Ok(Some((dealt, conc)))
        });
        match outcome {
            Ok(Some((dealt, conc))) => {
                let mut line = if self.doc.character.is_dead() {
                    format!("{amount} {:?} -> {dealt} dealt — INSTANT DEATH", kind)
                } else {
                    format!(
                        "{amount} {:?} -> {dealt} dealt (HP {})",
                        kind, self.doc.character.health.current
                    )
                };
                if let Some((name, broken)) = conc {
                    line += &format!(
                        "; concentration on {name} {}",
                        if broken { "BROKEN" } else { "held" }
                    );
                }
                self.report(line, cx);
            }
            Ok(None) => self.report(format!("{amount} damage while down (HP 0)",), cx),
            Err(()) => unreachable!("try_edit closure never errors here"),
        }
        cx.notify();
    }

    fn apply_heal(&mut self, amount: i64, cx: &mut Context<Self>) {
        self.doc.edit(|c| {
            c.health.current = (c.health.current + amount).min(c.max_health_total());
        });
        self.report(
            format!("healed {amount} (HP {})", self.doc.character.health.current),
            cx,
        );
        cx.notify();
    }

    fn on_roll_death_save(&mut self, _: &RollDeathSave, _: &mut Window, cx: &mut Context<Self>) {
        self.do_death_save(cx);
    }

    fn do_death_save(&mut self, cx: &mut Context<Self>) {
        // The engine resets the pips whenever HP > 0 (SRD: saves end when
        // you're no longer at 0 HP). Rolling from a standing sheet looked
        // like a counter that flip-flopped at 1 (live bug report
        // 2026-11-29) — refuse the roll instead of silently resetting.
        if self.doc.character.health.current > 0 {
            self.report(
                "not at 0 HP — death saves only apply while down \
                 (set saves manually on the Combat rows below)",
                cx,
            );
            return;
        }
        let outcome = self.doc.edit_return(|c| {
            let (roll, outcome) = c.roll_death_save(&mut rand::rng());
            (roll.natural, outcome)
        });
        let ds = &self.doc.character.death_saves;
        self.report(
            format!(
                "death save: nat {:?} -> {:?} ({}S/{}F{})",
                outcome.0,
                outcome.1,
                ds.successes,
                ds.failures,
                if ds.stable { ", stable" } else { "" }
            ),
            cx,
        );
        if self.doc.character.is_dead() {
            self.report("THE CHARACTER IS DEAD", cx);
        }
        cx.notify();
    }

    fn do_short_rest(&mut self, cx: &mut Context<Self>) {
        self.doc.edit(|c| c.short_rest());
        self.report("short rest — hit dice and short-rest meters restored", cx);
        cx.notify();
    }

    fn do_long_rest(&mut self, cx: &mut Context<Self>) {
        self.doc.edit(|c| c.long_rest());
        self.report("long rest — HP full, slots restored, exhaustion -1", cx);
        cx.notify();
    }

    fn on_short_rest(&mut self, _: &ShortRest, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.sell_gem(cx);
            cx.notify();
            return;
        }
        self.do_short_rest(cx);
    }

    fn on_long_rest(&mut self, _: &LongRest, _: &mut Window, cx: &mut Context<Self>) {
        self.do_long_rest(cx);
    }

    /// space: activate the selected row (skills/saves toggles, combat actions).
    fn on_toggle_row(&mut self, _: &ToggleRow, window: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Skills => self.toggle_skill_or_save(cx),
            Section::Combat => self.combat_activate(cx),
            Section::Spells => self.toggle_spell_row(cx),
            Section::Conditions => self.toggle_condition_row(cx),
            Section::Inventory => self.toggle_item_row(cx),
            Section::Purse => self.purse_activate(cx),
            Section::Companions => self.toggle_companion_row(cx),
            Section::Features => self.grant_activate(window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn toggle_skill_or_save(&mut self, cx: &mut Context<Self>) {
        if self.sel < 18 {
            let skill = Skill::ALL[self.sel];
            self.doc.edit(|c| {
                c.skills.proficiencies.toggle(skill);
            });
            let prof = self.doc.character.skills.proficiencies.contains(skill);
            self.report(
                format!(
                    "{} {}",
                    skill,
                    if prof { "proficient" } else { "not proficient" }
                ),
                cx,
            );
        } else if let Some((label, kind)) = PROF_LABELS.get(self.sel.saturating_sub(24)) {
            let on = self.doc.try_edit(move |c| {
                match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.toggle(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.toggle(*w),
                }
                Ok::<_, ()>(match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.contains(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.contains(*w),
                })
            });
            if let Ok(on) = on {
                self.report(
                    format!(
                        "{label} {}",
                        if on { "proficient" } else { "not proficient" }
                    ),
                    cx,
                );
            }
        } else if let Some(score) = SCORE_ROWS.get(self.sel - 18).copied() {
            let now = self.doc.try_edit(move |c| {
                let flag = match score {
                    Score::Str => &mut c.saving_throws.str,
                    Score::Dex => &mut c.saving_throws.dex,
                    Score::Con => &mut c.saving_throws.con,
                    Score::Int => &mut c.saving_throws.int,
                    Score::Wis => &mut c.saving_throws.wis,
                    Score::Cha => &mut c.saving_throws.cha,
                };
                *flag = !*flag;
                Ok::<_, ()>(*flag)
            });
            if let Ok(on) = now {
                self.report(
                    format!(
                        "{score} save {}",
                        if on { "proficient" } else { "not proficient" }
                    ),
                    cx,
                );
            }
        }
    }

    fn combat_activate(&mut self, cx: &mut Context<Self>) {
        match self.sel {
            0 => {
                self.field = Some((FieldTarget::Amount(true), Field::new("")));
                self.report("damage amount — enter applies", cx);
            }
            1 => {
                self.field = Some((FieldTarget::Amount(false), Field::new("")));
                self.report("heal amount — enter applies", cx);
            }
            3 => {
                let on = self.doc.edit_return(|c| {
                    c.armor_class.flat = match c.armor_class.flat {
                        Some(_) => None,
                        None => Some(c.armor_class_total()),
                    };
                    c.armor_class.flat
                });
                self.report(
                    match on {
                        Some(v) => format!("AC pinned to {v}"),
                        None => "AC derived from gear and Dex again".to_string(),
                    },
                    cx,
                );
            }
            6 => self.do_short_rest(cx),
            7 => self.do_long_rest(cx),
            8 => self.do_spend_hit_die(cx),
            9 => self.do_death_save(cx),
            13 => {
                let on = self.doc.edit_return(|c| {
                    c.death_saves.stable = !c.death_saves.stable;
                    c.death_saves.stable
                });
                self.report(
                    format!(
                        "death saves: {} ({}S/{}F)",
                        if on { "stable" } else { "unstable" },
                        self.doc.character.death_saves.successes,
                        self.doc.character.death_saves.failures
                    ),
                    cx,
                );
            }
            _ => {}
        }
    }

    /// Spend one hit die from the first class that has dice left.
    fn do_spend_hit_die(&mut self, cx: &mut Context<Self>) {
        let idx = self
            .doc
            .character
            .classes
            .classes
            .iter()
            .position(|k| k.healing_die_remaining > 0);
        let Some(idx) = idx else {
            self.report("no hit dice remaining", cx);
            return;
        };
        let healed = self.doc.edit_return(|c| c.spend_hit_die(idx, true));
        match healed {
            Some(amount) => {
                self.last_hit_die = Some((idx, amount));
                let c = &self.doc.character;
                self.report(
                    format!(
                        "hit die spent: +{amount} HP ({} / {}){}",
                        c.health.current,
                        c.max_health_total(),
                        if c.classes.classes[idx].healing_die_remaining == 0 {
                            " — last die"
                        } else {
                            ""
                        }
                    ),
                    cx,
                );
            }
            None => self.report("at max HP — no die spent", cx),
        }
    }

    /// +/- inside the Combat section, per selected row.
    /// +/- in the Inventory section: quantity up/down; a decrement that
    /// reaches 0 removes the item entirely.
    fn item_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some((name, qty, _)) = self.item_rows().get(self.sel).cloned() else {
            return;
        };
        let new = qty + delta as i32;
        if new <= 0 && qty > 0 && delta < 0 {
            let name_for_edit = name.clone();
            self.doc.edit(move |c| {
                c.inventory.0.remove(&name_for_edit);
            });
            self.report(format!("{name} removed from inventory"), cx);
            self.sel = self
                .sel
                .min(self.doc.character.inventory.0.len().saturating_sub(1));
        } else if new > 0 {
            let name_for_edit = name.clone();
            self.doc.edit(move |c| {
                if let Some(it) = c.inventory.0.get_mut(&name_for_edit) {
                    it.quantity = new;
                }
            });
            self.report(format!("{name} x{new}"), cx);
        }
    }

    fn combat_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        match self.sel {
            2 => {
                self.doc.edit(|c| {
                    c.health.bonus = (c.health.bonus + delta).max(0);
                });
                self.report(format!("temp HP {}", self.doc.character.health.bonus), cx);
            }
            4 => {
                self.doc.edit(|c| {
                    c.purse.gp = (c.purse.gp + delta).max(0);
                    c.purse.push_ledger(delta * 100, "Combat gold adjust");
                });
                self.report(format!("purse {}", self.doc.character.purse.display()), cx);
            }
            5 => {
                let lvl = (self.doc.character.exhaustion as i64 + delta).clamp(0, 6) as u8;
                self.doc.edit(|c| c.set_exhaustion(lvl));
                self.report(format!("exhaustion {lvl}"), cx);
            }
            10 => {
                self.doc.edit(|c| {
                    c.xp = (c.xp + delta * 100).max(0);
                });
                let c = &self.doc.character;
                let hint = if c.xp_ready_to_level() {
                    format!(
                        " — enough for level {} (level up when you want)",
                        c.classes.total_level() + 1
                    )
                } else {
                    c.xp_next_threshold()
                        .map_or(String::new(), |t| format!(" (next level at {t})"))
                };
                self.report(format!("xp {}{}", c.xp, hint), cx);
            }
            // Manual death saves (user ask 2026-11-29: external rolls).
            // Three successes stabilize; three failures kill — the
            // `stable` pip follows the successes automatically.
            11 => {
                let v = self.doc.edit_return(|c| {
                    c.death_saves.successes = (c.death_saves.successes + delta as i32).clamp(0, 3);
                    if c.death_saves.successes >= 3 {
                        c.death_saves.stable = true;
                    } else if delta < 0 {
                        c.death_saves.stable = false;
                    }
                    c.death_saves.successes
                });
                self.report(format!("death save successes {v}/3"), cx);
            }
            12 => {
                let v = self.doc.edit_return(|c| {
                    c.death_saves.failures = (c.death_saves.failures + delta as i32).clamp(0, 3);
                    c.death_saves.failures
                });
                let dead = self.doc.character.is_dead();
                self.report(
                    format!(
                        "death save failures {v}/3{}",
                        if dead { " — DEAD" } else { "" }
                    ),
                    cx,
                );
            }
            _ => self.report("+/- does nothing on this row", cx),
        }
        cx.notify();
    }

    fn on_edit_name(&mut self, _: &EditName, _: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section != Section::Basic {
            self.report("rename lives on the Basic tab ([ ] to switch)", cx);
            return;
        }
        let initial = self.doc.character.name.clone();
        let mut f = Field::new(&initial);
        f.select_all();
        self.field = Some((FieldTarget::Name, f));
        self.report("editing name — enter commits, esc cancels", cx);
        cx.notify();
    }

    fn commit_field(&mut self, cx: &mut Context<Self>) {
        let Some((target, field)) = self.field.take() else {
            return;
        };
        match target {
            FieldTarget::Name => {
                let text = field.text().trim().to_string();
                if !text.is_empty() {
                    self.doc.edit(|c| c.name = text.clone());
                    self.report(format!("renamed to {text}"), cx);
                }
            }
            FieldTarget::Roll(kind) => self.commit_roll(kind, field.text().trim(), cx),
            FieldTarget::NewItem => {
                let text = field.text().trim().to_string();
                if text.is_empty() {
                    self.report("item name needed", cx);
                } else {
                    let name = text.clone();
                    let added = self.doc.try_edit(move |c| {
                        Ok::<_, ()>(
                            c.inventory
                                .0
                                .insert(name.clone(), Item::new(name))
                                .is_none(),
                        )
                    });
                    self.report(
                        match added {
                            Ok(true) => format!("added {text}"),
                            _ => format!("{text} already in inventory"),
                        },
                        cx,
                    );
                }
            }
            FieldTarget::Amount(damage) => {
                let text = field.text().trim().to_string();
                match text.parse::<i64>() {
                    Ok(n) if n > 0 => {
                        if damage {
                            self.apply_damage(n, cx);
                        } else {
                            self.apply_heal(n, cx);
                        }
                    }
                    _ => self.report("enter a positive whole number", cx),
                }
            }
            FieldTarget::PurseAdd | FieldTarget::PurseSpend => {
                let add = matches!(target, FieldTarget::PurseAdd);
                let (amount, note) = Self::purse_note(field.text().trim());
                let default = self
                    .purse_coin_at(self.sel)
                    .unwrap_or(blackletter_types::sheet::purse::Coin::Gp);
                let Some(cp) = Self::parse_purse_amount(amount, default) else {
                    self.report("e.g. 50, 15g 5s, or 2p 4g 30cp", cx);
                    cx.notify();
                    return;
                };
                if cp == 0 {
                    self.report("enter an amount", cx);
                    cx.notify();
                    return;
                }
                let note = if note.is_empty() {
                    if add { "Added" } else { "Spent" }
                } else {
                    note
                };
                if add {
                    // Credit lands in whole denominations, largest
                    // first (loot splits like the table hands it out).
                    self.doc.edit(|c| {
                        let mut rest = cp;
                        for coin in blackletter_types::sheet::purse::Coin::DESC {
                            let n = rest / coin.cp_value();
                            if n > 0 {
                                c.purse.set_count(coin, c.purse.count(coin) + n);
                                rest -= n * coin.cp_value();
                            }
                        }
                        c.purse.push_ledger(cp, note);
                    });
                    self.report(
                        format!("+{} — {}", cp, self.doc.character.purse.display()),
                        cx,
                    );
                } else {
                    let res = self.doc.try_edit(|c| c.purse.pay_cp(cp, note));
                    match res {
                        Ok(pay) => {
                            let given: Vec<_> = pay
                                .given
                                .iter()
                                .map(|(c, n)| format!("{n}{}", c.label()))
                                .collect();
                            let change: Vec<_> = pay
                                .change
                                .iter()
                                .map(|(c, n)| format!("{n}{}", c.label()))
                                .collect();
                            let mut msg = format!("paid {} ({})", cp, given.join("+"));
                            if !change.is_empty() {
                                msg.push_str(&format!(" — change {}", change.join("+")));
                            }
                            self.report(msg, cx);
                        }
                        Err(e) => self.report(e.to_string(), cx),
                    }
                }
            }
            FieldTarget::PurseSet => {
                let text = field.text().trim();
                let Some(coin) = self.purse_coin_at(self.sel) else {
                    self.report("select a coin row first", cx);
                    cx.notify();
                    return;
                };
                match text.parse::<i64>() {
                    Ok(n) if n >= 0 => {
                        let before = self.doc.character.purse.count(coin);
                        self.doc.edit(|c| {
                            c.purse.set_count(coin, n);
                            let d = n - before;
                            if d != 0 {
                                c.purse.push_ledger(d * coin.cp_value(), "Set exact");
                            }
                        });
                        self.report(
                            format!(
                                "{} {} — {}",
                                coin.label(),
                                n,
                                self.doc.character.purse.display()
                            ),
                            cx,
                        );
                    }
                    _ => self.report("enter a whole number", cx),
                }
            }
            FieldTarget::NewGem => {
                // 'name 50gp' / 'Bloodstone x2 50gp' — value in the
                // last token with a coin suffix.
                let text = field.text().trim().to_string();
                let mut parts: Vec<&str> = text.split_whitespace().collect();
                let value = match parts.last() {
                    Some(t) if matches!(t.chars().last(), Some('g' | 's' | 'c' | 'e' | 'p')) => {
                        match Self::parse_purse_amount(t, blackletter_types::sheet::purse::Coin::Gp)
                        {
                            Some(cp) => {
                                parts.pop();
                                cp
                            }
                            None => 0,
                        }
                    }
                    _ => 0,
                };
                let mut qty = 1i64;
                if let Some(t) = parts.last().and_then(|t| t.strip_prefix('x'))
                    && let Ok(q) = t.parse::<i64>()
                {
                    qty = q.max(1);
                    parts.pop();
                }
                let name = parts.join(" ");
                if name.is_empty() || value == 0 {
                    self.report("name and value needed — 'Bloodstone 50gp'", cx);
                    cx.notify();
                    return;
                }
                self.doc.edit(|c| {
                    c.purse.add_treasure(&name, qty, value);
                    c.purse
                        .push_ledger(value * qty, &format!("Acquired {qty}x {name}"));
                });
                self.report(format!("added {qty}x {name} ({value} cp each)"), cx);
            }
        }
        cx.notify();
    }

    fn on_field_submit(
        &mut self,
        _: &crate::field::FieldSubmit,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_field(cx);
    }

    fn on_field_cancel(
        &mut self,
        _: &crate::field::FieldCancel,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field.take().is_some() {
            self.report("edit cancelled", cx);
            cx.notify();
        }
    }

    // ---- SRD pickers (plan Task 4.2) ----

    /// Which picker `/` opens from each section.
    fn kind_for_section(section: Section) -> Option<PickKind> {
        match section {
            Section::Basic => Some(PickKind::Race),
            Section::Spells => Some(PickKind::Spell),
            Section::Inventory => Some(PickKind::Item),
            Section::Features => Some(PickKind::Feat),
            _ => None,
        }
    }

    fn on_open_picker(&mut self, _: &OpenPicker, window: &mut Window, cx: &mut Context<Self>) {
        match Self::kind_for_section(self.section) {
            Some(kind) => self.open_picker(kind, window, cx),
            None => self.report("no SRD picker in this section", cx),
        }
    }

    fn open_picker(&mut self, kind: PickKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — pickers disabled", cx);
            return;
        };
        let lib = self.library.read(cx).clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::new(
                kind,
                corpus,
                Some(&lib),
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_pick(kind, outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            "picker: type to filter, up/down move, enter picks, esc closes",
            cx,
        );
        cx.notify();
    }

    /// Open the custom-entry creation form for the current section's kind
    /// (plan Task 4.3): the menu for adding homebrew content to the library.
    fn on_new_custom(&mut self, _: &NewCustom, window: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.field = Some((FieldTarget::NewGem, Field::new("")));
            self.report(
                "gem / art object — 'name 50gp' (qty xN, value in gp/sp/cp)",
                cx,
            );
            cx.notify();
            return;
        }
        let Some(kind) = Self::kind_for_section(self.section) else {
            self.report("no custom-entry menu in this section", cx);
            return;
        };
        if kind == PickKind::Race {
            // Races carry traits, bonuses, and languages — a flat form is
            // the wrong shape; creation stays deferred (plan note).
            self.report("custom races not supported yet", cx);
            return;
        }
        if self.picker.is_some() || self.form.is_some() {
            return;
        }
        let specs = form_specs(kind);
        let title = format!("New custom {} (saved to the library)", kind.label());
        let sheet = cx.entity().downgrade();
        let form = cx.new(|cx| {
            crate::form::Form::new(
                title,
                &specs,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.on_form(kind, outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.form = Some(form.clone());
        window.focus(&form.read(cx).focus_handle(cx), cx);
        self.report("fill the rows, then ctrl-s to save", cx);
        cx.notify();
    }

    /// The form's answer: dismiss it, turn the pairs into a typed entry,
    /// insert it into the library, and cache the library to disk.
    fn on_form(
        &mut self,
        kind: PickKind,
        outcome: crate::form::FormOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form = None;
        window.focus(&self.focus_handle, cx);
        let crate::form::FormOutcome::Saved(pairs) = outcome else {
            self.report("form closed", cx);
            cx.notify();
            return;
        };
        use std::str::FromStr;
        let get = |label: &str| {
            pairs
                .iter()
                .find(|(l, _)| l == label)
                .map(|(_, v)| v.trim().to_owned())
                .unwrap_or_default()
        };
        let name = get("name");
        if name.is_empty() {
            self.report("a name is required — nothing saved", cx);
            cx.notify();
            return;
        }
        let entry = match kind {
            PickKind::Spell => {
                use blackletter_types::sheet::spells::Spell;
                Spell {
                    name: name.clone(),
                    desc: get("description"),
                    level: get("level").parse().unwrap_or(1),
                    school: blackletter_types::sheet::spells::School::from_str(&get("school"))
                        .unwrap_or_default(),
                    cast_time: get("cast time"),
                    range: get("range"),
                    duration: get("duration"),
                    ..Default::default()
                }
            }
            PickKind::Item => {
                let mut item = Item::new(name.clone());
                item.description = get("description");
                item.quantity = get("quantity").parse().unwrap_or(1).max(1);
                // Item branch returns the Item; Spell arm returns a Spell —
                // the match below dispatches per kind, so arms stay separate.
                let dup = self
                    .library
                    .update(cx, |lib, _| lib.items.insert(name.clone(), item).is_some());
                self.finish_library_add(kind, name, dup, cx);
                cx.notify();
                return;
            }
            PickKind::Feat => {
                let feat = blackletter_types::sheet::feat::Feat {
                    name: name.clone(),
                    desc: get("description"),
                    feature: None,
                    source: None,
                };
                let dup = self
                    .library
                    .update(cx, |lib, _| lib.feats.insert(name.clone(), feat).is_some());
                self.finish_library_add(kind, name, dup, cx);
                cx.notify();
                return;
            }
            PickKind::Feature => {
                let desc = get("description");
                let meter = blackletter_types::sheet::feature::charge_meter(&name, &desc);
                let mut effects = if desc.is_empty() {
                    Vec::new()
                } else {
                    vec![blackletter_types::sheet::feature::Effect::Custom(desc)]
                };
                if let Some(m) = meter {
                    effects.push(blackletter_types::sheet::feature::Effect::Meter(m));
                }
                let feat = blackletter_types::feature::Feature {
                    roll_triggers: Vec::new(),
                    name: name.clone(),
                    source: None,
                    effects,
                };
                let dup = self.library.update(cx, |lib, _| {
                    lib.features.insert(name.clone(), feat).is_some()
                });
                self.finish_library_add(kind, name, dup, cx);
                cx.notify();
                return;
            }
            PickKind::Trait => {
                let tr = blackletter_types::sheet::traits::Trait {
                    name: name.clone(),
                    desc: get("description"),
                    feature: None,
                    source: None,
                };
                let dup = self
                    .library
                    .update(cx, |lib, _| lib.traits.insert(name.clone(), tr).is_some());
                self.finish_library_add(kind, name, dup, cx);
                cx.notify();
                return;
            }
            PickKind::Race
            | PickKind::Class
            | PickKind::Background
            | PickKind::Subrace
            | PickKind::Character
            | PickKind::Ability
            | PickKind::Subclass => {
                unreachable!("on_new_custom rejects these kinds")
            }
        };
        let dup = self.library.update(cx, |lib, _| {
            lib.spells.insert(name.clone(), entry).is_some()
        });
        self.finish_library_add(kind, name, dup, cx);
        cx.notify();
    }

    /// Shared tail of a library add: duplicate report or save-to-disk
    /// report (Task 4.3: added content is cached for future sessions).
    /// Also notifies the library entity — the wiki follows it via
    /// observe, and a bare struct mutation never notifies on its own.
    fn finish_library_add(
        &mut self,
        kind: PickKind,
        name: String,
        dup: bool,
        cx: &mut Context<Self>,
    ) {
        self.library.update(cx, |_, cx| cx.notify());
        if dup {
            self.report(
                format!("{name} is already in the library — nothing saved"),
                cx,
            );
            return;
        }
        let saved = self
            .root
            .update(cx, |r, cx| r.save_library(cx))
            .unwrap_or(false);
        let noun = match kind {
            PickKind::Spell => "spell",
            PickKind::Item => "item",
            PickKind::Feat => "feat",
            PickKind::Feature => "feature",
            PickKind::Trait => "trait",
            PickKind::Race => "race",
            PickKind::Class | PickKind::Background | PickKind::Subrace => "entry",
            PickKind::Character => "character",
            PickKind::Ability => "ability",
            PickKind::Subclass => "subclass",
        };
        if saved {
            self.report(
                format!("added custom {noun} {name} to the library (saved)"),
                cx,
            );
        } else {
            self.report(
                format!("added custom {noun} {name} (could not save library file)"),
                cx,
            );
        }
    }

    /// The picker's answer: dismiss it, refocus the sheet, apply the choice.
    fn on_pick(
        &mut self,
        kind: PickKind,
        outcome: PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            PickerOutcome::Chosen(index) => self.apply_pick(kind, &index, cx),
            PickerOutcome::Cancelled => self.report("picker closed", cx),
        }
        cx.notify();
    }

    /// Wiki badge: is this entry already on the loaded character?
    /// Clone for the wiki's sheet-aware lenses (`owned:` / `eligible:`):
    /// query-time snapshot, no live coupling.
    #[must_use]
    pub fn character_snapshot(&self) -> blackletter_types::sheet::Character {
        self.doc.character.clone()
    }

    pub fn knows_entry(&self, kind: PickKind, name: &str) -> bool {
        let c = &self.doc.character;
        match kind {
            PickKind::Spell => c.spells.spells.contains_key(name),
            PickKind::Item => c.inventory.0.contains_key(name),
            PickKind::Feat | PickKind::Feature | PickKind::Trait => c.has_grant(name),
            _ => false,
        }
    }

    /// Wiki effect preview: what adding this entry would change, computed
    /// on a clone of the character — the live sheet is never touched.
    /// Items are previewed equipped (that's where their numbers live).
    pub fn preview_add(&self, kind: PickKind, index: &str) -> Vec<String> {
        self.preview_add_opt(kind, index).unwrap_or_default()
    }

    fn preview_add_opt(&self, kind: PickKind, index: &str) -> Option<Vec<String>> {
        if Library::is_custom(index) {
            return None;
        }
        let corpus = self.corpus.as_ref()?;
        let before = self.doc.character.modifiers();
        let mut c = self.doc.character.clone();
        match kind {
            PickKind::Spell => {
                let db = corpus.spell(index)?;
                let Ok(sp) =
                    blackletter_types::sheet::spells::Spell::try_from_database(db.clone(), &c)
                else {
                    return None;
                };
                c.spells.spells.insert(sp.name.clone(), sp);
            }
            PickKind::Item => {
                let eq = corpus.item(index)?;
                let Ok(mut item) = Item::try_from_database(eq.clone()) else {
                    return None;
                };
                item.equipped = true;
                c.inventory.0.insert(item.name.clone(), item);
            }
            PickKind::Feat => {
                let db = corpus.feats.iter().find(|f| f.index == index)?.clone();
                c.add_feat(blackletter_types::sheet::feat::Feat::try_from_database(db));
            }
            PickKind::Trait => {
                let db = corpus.traits.iter().find(|t| t.index == index)?.clone();
                c.add_trait(blackletter_types::sheet::traits::Trait {
                    name: db.name.clone(),
                    desc: db.desc.join("\n\n"),
                    feature: None,
                    source: None,
                });
            }
            PickKind::Feature => {
                let db = corpus.feature(index)?;
                c.add_feature(blackletter_types::feature::Feature {
                    roll_triggers: Vec::new(),
                    name: db.name.clone(),
                    source: None,
                    effects: vec![],
                });
            }
            _ => return None,
        }
        let mut out = diff_modifiers(&before, &c.modifiers());
        if out.is_empty() {
            out.push("no numeric change - the effect is in the text".to_string());
        }
        Some(out)
    }

    /// Wiki f2: import through the picker's engine path and hand back the
    /// report line so the wiki can echo it on its own status.
    pub fn add_from_wiki(&mut self, kind: PickKind, index: &str, cx: &mut Context<Self>) -> String {
        self.apply_pick(kind, index, cx);
        self.roll_log
            .last()
            .cloned()
            .unwrap_or_else(|| "added".to_string())
    }

    /// Import the picked corpus entry into the sheet through the engine's
    /// conversions, reporting success and failure to the status bar.
    fn apply_pick(&mut self, kind: PickKind, index: &str, cx: &mut Context<Self>) {
        if Library::is_custom(index) {
            self.apply_custom_pick(kind, index, cx);
            return;
        }
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let srd = || blackletter_types::sheet::source::Source::Single("SRD (2014)".into());
        match kind {
            PickKind::Spell => {
                let Some(db) = corpus.spell(index).cloned() else {
                    self.report("corpus entry vanished", cx);
                    return;
                };
                let outcome = self.doc.try_edit(|c| {
                    let sp =
                        blackletter_types::sheet::spells::Spell::try_from_database(db.clone(), c)?;
                    let name = sp.name.clone();
                    if c.spells.spells.insert(name.clone(), sp).is_some() {
                        anyhow::bail!("{name} is already in the spellbook");
                    }
                    Ok(name)
                });
                match outcome {
                    Ok(name) => self.report(format!("added {name} to the spellbook"), cx),
                    Err(e) => self.report(format!("could not add spell: {e}"), cx),
                }
            }
            PickKind::Item => {
                let Some(eq) = corpus.item(index).cloned() else {
                    self.report("corpus entry vanished", cx);
                    return;
                };
                let outcome = self.doc.try_edit(|c| {
                    let item = Item::try_from_database(eq.clone())?;
                    let name = item.name.clone();
                    if c.inventory.0.insert(name.clone(), item).is_some() {
                        anyhow::bail!("{name} is already in the inventory");
                    }
                    Ok(name)
                });
                match outcome {
                    Ok(name) => self.report(format!("added {name} to the inventory"), cx),
                    Err(e) => self.report(format!("could not add item: {e}"), cx),
                }
            }
            PickKind::Feat => {
                let Some(db) = corpus.feats.iter().find(|f| f.index == index).cloned() else {
                    self.report("corpus entry vanished", cx);
                    return;
                };
                let feat = blackletter_types::sheet::feat::Feat::try_from_database(db);
                let name = feat.name.clone();
                if self.doc.character.has_grant(&name) {
                    self.report(format!("{name} already granted"), cx);
                    return;
                }
                self.doc.edit(|c| c.add_feat(feat));
                self.report(format!("added feat {name}"), cx);
            }
            PickKind::Race => {
                let Some(db) = corpus.races.iter().find(|r| r.index == index).cloned() else {
                    self.report("corpus entry vanished", cx);
                    return;
                };
                let race = blackletter_types::sheet::race::Race::try_from_database(db);
                let name = race.name.clone();
                self.doc.edit(|c| c.race = Some(race));
                self.report(format!("race set to {name}"), cx);
            }
            PickKind::Trait => {
                let Some(db) = corpus.traits.iter().find(|t| t.index == index).cloned() else {
                    self.report("corpus entry vanished", cx);
                    return;
                };
                let tr = blackletter_types::sheet::traits::Trait {
                    name: db.name.clone(),
                    desc: db.desc.join("\n\n"),
                    feature: None,
                    source: Some(srd()),
                };
                let name = tr.name.clone();
                if self.doc.character.has_grant(&name) {
                    self.report(format!("{name} already granted"), cx);
                    return;
                }
                self.doc.edit(|c| c.add_trait(tr));
                self.report(format!("added trait {name}"), cx);
            }
            PickKind::Class | PickKind::Background | PickKind::Subrace => {
                // Wizard-only kinds; the sheet never opens these pickers.
                self.report("that picker belongs to the creation wizard", cx);
            }
            PickKind::Character | PickKind::Ability | PickKind::Subclass => {
                // Root-owned: the character switcher never reaches the sheet.
                self.report("the character picker is handled by the app root", cx);
            }
            PickKind::Feature => {
                let Some(db) = corpus.feature(index).cloned() else {
                    self.report("corpus entry vanished", cx);
                    return;
                };
                let feat = blackletter_types::feature::Feature {
                    roll_triggers: Vec::new(),
                    name: db.name.clone(),
                    source: Some(srd()),
                    effects: vec![],
                };
                let name = feat.name.clone();
                if self.doc.character.has_grant(&name) {
                    self.report(format!("{name} already granted"), cx);
                    return;
                }
                self.doc.edit(|c| {
                    c.add_feature(feat);
                    c.sync_health_bonuses();
                });
                self.report(format!("added feature {name}"), cx);
            }
        }
    }

    /// A library pick needs no conversion — entries are already sheet
    /// types — only the same duplicate checks and grant bookkeeping.
    fn apply_custom_pick(&mut self, kind: PickKind, index: &str, cx: &mut Context<Self>) {
        let Some(name) = Library::custom_name(index).map(str::to_owned) else {
            return;
        };
        let lib = self.library.read(cx).clone();
        match kind {
            PickKind::Spell => {
                let Some(sp) = lib.spells.get(&name).cloned() else {
                    self.report("library entry vanished", cx);
                    return;
                };
                let outcome = self.doc.try_edit(|c| {
                    let name = sp.name.clone();
                    if c.spells.spells.insert(name.clone(), sp).is_some() {
                        anyhow::bail!("{name} is already in the spellbook");
                    }
                    Ok(name)
                });
                match outcome {
                    Ok(name) => self.report(format!("added {name} to the spellbook"), cx),
                    Err(e) => self.report(format!("could not add spell: {e}"), cx),
                }
            }
            PickKind::Item => {
                let Some(item) = lib.items.get(&name).cloned() else {
                    self.report("library entry vanished", cx);
                    return;
                };
                let outcome = self.doc.try_edit(|c| {
                    let name = item.name.clone();
                    if c.inventory.0.insert(name.clone(), item).is_some() {
                        anyhow::bail!("{name} is already in the inventory");
                    }
                    Ok(name)
                });
                match outcome {
                    Ok(name) => self.report(format!("added {name} to the inventory"), cx),
                    Err(e) => self.report(format!("could not add item: {e}"), cx),
                }
            }
            PickKind::Feat => {
                let Some(feat) = lib.feats.get(&name).cloned() else {
                    self.report("library entry vanished", cx);
                    return;
                };
                let name = feat.name.clone();
                if self.doc.character.has_grant(&name) {
                    self.report(format!("{name} already granted"), cx);
                    return;
                }
                self.doc.edit(|c| c.add_feat(feat));
                self.report(format!("added feat {name}"), cx);
            }
            PickKind::Race => {
                let Some(race) = lib.races.get(&name).cloned() else {
                    self.report("library entry vanished", cx);
                    return;
                };
                let name = race.name.clone();
                self.doc.edit(|c| c.race = Some(race));
                self.report(format!("race set to {name}"), cx);
            }
            PickKind::Trait => {
                let Some(tr) = lib.traits.get(&name).cloned() else {
                    self.report("library entry vanished", cx);
                    return;
                };
                let name = tr.name.clone();
                if self.doc.character.has_grant(&name) {
                    self.report(format!("{name} already granted"), cx);
                    return;
                }
                self.doc.edit(|c| c.add_trait(tr));
                self.report(format!("added trait {name}"), cx);
            }
            PickKind::Class | PickKind::Background | PickKind::Subrace => (),
            PickKind::Character | PickKind::Ability | PickKind::Subclass => (),
            PickKind::Feature => {
                let Some(feat) = lib.features.get(&name).cloned() else {
                    self.report("library entry vanished", cx);
                    return;
                };
                let name = feat.name.clone();
                if self.doc.character.has_grant(&name) {
                    self.report(format!("{name} already granted"), cx);
                    return;
                }
                self.doc.edit(|c| {
                    c.add_feature(feat);
                });
                self.report(format!("added feature {name}"), cx);
            }
        }
    }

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

    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.section;
        div()
            .w(gpui::px(150.))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(theme::surface())
            .child(div().text_sm().text_color(theme::dim()).child("SECTIONS"))
            .children(Section::ALL.iter().map(|s| {
                div()
                    .id(s.label())
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(*s == active, |d| d.bg(theme::active()))
                    .text_color(if *s == active {
                        theme::text()
                    } else {
                        theme::muted()
                    })
                    .hover(|d| d.text_color(theme::accent_hover()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = *s;
                        this.sel = 0;
                        cx.notify();
                    }))
                    .child(s.label())
            }))
    }

    fn summary(&self) -> AnyElement {
        let c = &self.doc.character;
        let senses = c.passive_senses();
        let col = |label: &'static str, value: String| {
            div()
                .flex()
                .justify_between()
                .child(div().text_sm().text_color(theme::muted()).child(label))
                .child(div().text_sm().child(value))
        };
        // AC/HP stat header (design-language.md §5): 20px mono values in
        // a two-column block over a hairline divider.
        let stat = |label: &'static str, value: String| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().text_color(theme::muted()).child(label))
                .child(
                    div()
                        .font_family(design::MONO)
                        .text_size(gpui::px(20.))
                        .child(value),
                )
        };
        div()
            .w(gpui::px(220.))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(theme::surface())
            .child(div().text_sm().text_color(theme::dim()).child("SUMMARY"))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .pt_1()
                    .child(stat("AC", c.armor_class_total().to_string()))
                    .child(stat(
                        "HP",
                        format!(
                            "{}/{}{}",
                            c.health.current,
                            c.max_health_total(),
                            if c.health.bonus > 0 {
                                format!("+{}", c.health.bonus)
                            } else {
                                String::new()
                            }
                        ),
                    )),
            )
            .child(
                div()
                    .h(gpui::px(design::HAIRLINE))
                    .bg(theme::border())
                    .my_1(),
            )
            .child(col("Speed", format!("{} ft", c.speed_total())))
            .child(col("PB", format!("+{}", c.skills.proficiency_bonus)))
            .child(col("Passive Perception", senses.perception.to_string()))
            .child(col("Exhaustion", c.exhaustion.to_string()))
            .child(col(
                "Purse",
                format!("{:.1} gp", c.purse.total_cp() as f64 / 100.0),
            ))
            .child(match &c.concentrating {
                Some(k) => div()
                    .text_sm()
                    .text_color(theme::warn())
                    .child(format!("Concentrating: {}", k.spell_name)),
                None => div().text_sm().text_color(theme::dim()).child("—"),
            })
            .when(self.doc.character.needs_spell_prep, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme::accent())
                        .child("Prepare spells (long rest)"),
                )
            })
            .into_any_element()
    }

    fn center(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.section {
            Section::Basic => self.basic_section(cx),
            Section::Abilities => self.abilities_section(cx),
            Section::Skills => self.skills_section(cx),
            Section::Combat => self.combat_section(cx),
            Section::Spells => self.spells_section(cx),
            Section::Conditions => self.conditions_section(cx),
            Section::Inventory => self.inventory_section(cx),
            Section::Purse => self.purse_section(cx),
            Section::Companions => self.companions_section(cx),
            Section::Features => self.features_section(cx),
            Section::Notes => self.notes_section(cx),
        }
    }

    /// Turn a section's root div into the center column's scroll viewport:
    /// it takes the space between the field bar and the tray, may shrink
    /// below its content height, and scrolls (wheel + scroll_to_item).
    /// The scroll modifiers live on `Stateful<Div>` only, hence the id.
    /// The handle tracks THIS div's direct children, so `scroll_child`
    /// must index them, not the logical row numbers.
    fn scrollable(&self, d: gpui::Div) -> gpui::Stateful<gpui::Div> {
        d.flex_1()
            .min_h_0()
            .id("section-scroll")
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
    }

    /// Standard section frame (user ruling 2026-11-29): the header line
    /// and the hotkey legend live OUTSIDE the scroll viewport, so
    /// keyboard scrolling can never push them out of view; only the rows
    /// scroll. `scroll_child` indexes the rows as direct children.
    fn section_frame(
        &self,
        header: Option<AnyElement>,
        rows: Vec<AnyElement>,
        footers: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when_some(header, |d, h| d.child(h))
            .child(
                self.scrollable(div().flex().flex_col().gap_0().px_2().py_1())
                    .children(rows),
            )
            .children(footers)
            .into_any_element()
    }

    /// 1 when an expanded description block sits above the selected row
    /// (expanded rows paint an extra child after themselves).
    fn expanded_before(&self) -> usize {
        match self.expanded {
            Some((s, i)) if s == self.section && i < self.sel => 1,
            _ => 0,
        }
    }

    /// Child index (within the scroll viewport's direct children) of the
    /// selected row, for ScrollHandle::scroll_to_item.
    fn scroll_child(&self) -> usize {
        match self.section {
            // name, Race, Background, Languages, Level, XP, CLASSES
            // header, then class rows.
            Section::Basic => 7 + self.class_sel,
            // rows are the first children.
            Section::Abilities => self.sel,
            // 18 skills, saves header, 6 saves, profs header, 6 profs.
            Section::Skills => match self.sel {
                s if s < 18 => s,
                s if s < 24 => s + 1,
                s => s + 2,
            },
            Section::Combat => self.sel,
            Section::Spells => {
                // The CANTRIPS/LEVEL n group headers are scroll children
                // too: count the distinct level groups up to and
                // including the cursor row.
                let spells = self.spell_rows();
                let mut headers = 0usize;
                let mut prev: Option<i64> = None;
                for (_, l) in spells.iter().take(self.sel.saturating_add(1)) {
                    if prev != Some(*l) {
                        headers += 1;
                    }
                    prev = Some(*l);
                }
                self.sel + headers + self.expanded_before()
            }
            // The Purse section's COINS/GEMS group headers are scroll
            // children too: 2 headers before the first gem row.
            Section::Purse => {
                self.sel + usize::from(self.sel >= Self::COIN_ROWS) + self.expanded_before()
            }
            Section::Inventory | Section::Companions | Section::Features | Section::Conditions => {
                self.sel + self.expanded_before()
            }
            Section::Notes => 0,
        }
    }

    /// Keep the selected row inside the scroll viewport after the
    /// selection moved (j/k, section switches).
    fn scroll_sel_into_view(&self) {
        self.scroll.scroll_to_item(self.scroll_child());
    }

    fn basic_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .w(gpui::px(90.))
                        .text_sm()
                        .text_color(theme::muted())
                        .child(label),
                )
                .child(div().text_sm().child(value))
        };
        let classes: Vec<_> = c
            .classes
            .classes
            .iter()
            .enumerate()
            .map(|(i, cl)| {
                let selected = i == self.class_sel;
                div()
                    .id(("class", i))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(selected, |d| d.bg(theme::raised()))
                    .when(!selected, |d| d.hover(|d| d.bg(theme::surface_alt())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.class_sel = i;
                        cx.notify();
                    }))
                    .child(format!(
                        "{} — level {} ({:?} hit die){}",
                        cl.class,
                        cl.level.0,
                        cl.hit_dice,
                        if i == 0 && c.classes.classes.len() > 1 {
                            "  [first]"
                        } else {
                            ""
                        }
                    ))
            })
            .collect();
        self.scrollable(div())
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(div().text_lg().child(c.name.clone()))
            // No FieldElement here: the root center column renders the one
            // shared field for every section (a second copy double-painted
            // it in Basic).
            .child(row(
                "Race",
                c.race.as_ref().map_or("—".into(), |r| r.name.clone()),
            ))
            .child(row(
                "Background",
                c.background.as_ref().map_or("—".into(), |b| b.name.clone()),
            ))
            .child(row(
                "Languages",
                if c.languages.languages.is_empty() {
                    "—".into()
                } else {
                    c.languages.to_string()
                },
            ))
            .child(row("Level", c.classes.total_level().to_string()))
            .child(row("XP", {
                let mut xp = c.xp.to_string();
                if c.xp_ready_to_level() {
                    xp.push_str("  (enough for another level — your call)");
                } else if let Some(t) = c.xp_next_threshold() {
                    xp.push_str(&format!("  (next at {t})"));
                }
                xp
            }))
            .child(
                div()
                    .mt_1()
                    .text_sm()
                    .text_color(theme::dim())
                    .child("CLASSES (j/k select, +/- level, enter details, M remove class)"),
            )
            .children(classes)
            .into_any_element()
    }

    fn row(&self, i: usize, text: String, cx: &mut Context<Self>) -> AnyElement {
        self.row_gutter(i, None, text, Vec::new(), cx)
    }

    /// List row with the unified 28px status gutter
    /// (design-language.md §5, catch-point 2): the marker — proficiency
    /// ◆/◇, cast-mode letter, active dot — centers inside the gutter so
    /// every row title in every section sits on the same vertical rail.
    fn row_gutter(
        &self,
        i: usize,
        gutter: Option<(&'static str, gpui::Hsla)>,
        label: String,
        trailing: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = i == self.sel;
        div()
            .id(("row", i))
            .px_2()
            .py_1()
            .rounded_md()
            .when(selected, |d| d.bg(theme::raised()))
            // Hover rule (design-language.md §4): an unselected row
            // steps one surface up under the pointer.
            .when(!selected, |d| d.hover(|d| d.bg(theme::surface_alt())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sel = i;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // Cursor bar always occupies its slot; only the fill
                    // toggles, so selecting never nudges the title right.
                    .child(
                        div()
                            .w(gpui::px(2.))
                            .h_full()
                            .when(selected, |d| d.bg(theme::accent())),
                    )
                    .child(
                        div()
                            .w(gpui::px(design::GUTTER))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(gutter, |d, (m, col)| {
                                d.child(div().text_xs().text_color(col).child(m))
                            }),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children(trailing),
            )
            .into_any_element()
    }

    /// 18px semantic pill (design-language.md §4): tint fill, semantic text.
    fn pill(text: String, color: gpui::Hsla) -> AnyElement {
        div()
            .h(gpui::px(design::BADGE))
            .px(gpui::px(design::SPACE_1))
            .flex()
            .items_center()
            .rounded_full()
            .bg(theme::tint(color, 0.15))
            .text_xs()
            .text_color(color)
            .child(text)
            .into_any_element()
    }

    /// Disclosure drawer (design-language.md §4): expanded prose inset on
    /// `surface()` with a 2px `border_strong()` left rule (child div — no
    /// `border_l_*` helpers in pinned gpui) and 8x12 padding.
    fn drawer(id: (&'static str, usize), text: String) -> AnyElement {
        div()
            .id(id)
            .flex()
            .max_h(gpui::px(200.))
            .overflow_y_scroll()
            .bg(theme::surface())
            .child(div().w(gpui::px(2.)).bg(theme::border_strong()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py_2()
                    .px_3()
                    .text_sm()
                    .text_color(theme::subtext())
                    .child(text),
            )
            .into_any_element()
    }

    /// Action row (`+ add …`, design-language.md §4): 1px `border()` top
    /// divider, `subtext()` label, `accent()` `+` glyph. Still a selectable
    /// row — every action stays keyboard-reachable.
    /// Uppercase group label inside a section (11px/600 muted,
    /// design-language.md §5).
    fn group_header(label: &'static str) -> AnyElement {
        div()
            .px_2()
            .pt_2()
            .pb_1()
            .text_xs()
            .font_weight(gpui::FontWeight(600.))
            .text_color(theme::muted())
            .child(label)
            .into_any_element()
    }

    fn action_row(&self, i: usize, label: String, cx: &mut Context<Self>) -> AnyElement {
        let selected = i == self.sel;
        div()
            .id(("row", i))
            .border_t_1()
            .border_color(theme::border())
            .px_2()
            .py_1()
            .when(selected, |d| d.bg(theme::raised()))
            // Hover rule (design-language.md §4): an unselected row
            // steps one surface up under the pointer.
            .when(!selected, |d| d.hover(|d| d.bg(theme::surface_alt())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sel = i;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(gpui::px(2.))
                            .h_full()
                            .when(selected, |d| d.bg(theme::accent())),
                    )
                    .child(div().w(gpui::px(design::GUTTER)))
                    .child(div().text_sm().text_color(theme::accent()).child("+"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme::subtext())
                            .child(label),
                    ),
            )
            .into_any_element()
    }

    /// Like `row`, but the pip string gets its own color: spell-slot
    /// meters ride `arcane`, feature charge meters ride `accent`
    /// (theme.rs semantic roles).
    fn row_pips(
        &self,
        i: usize,
        label: String,
        pips: String,
        left: String,
        pip_color: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = i == self.sel;
        div()
            .id(("row", i))
            .px_2()
            .py_1()
            .rounded_md()
            .when(selected, |d| d.bg(theme::raised()))
            // Hover rule (design-language.md §4): an unselected row
            // steps one surface up under the pointer.
            .when(!selected, |d| d.hover(|d| d.bg(theme::surface_alt())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sel = i;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .w(gpui::px(2.))
                            .h_full()
                            .when(selected, |d| d.bg(theme::accent())),
                    )
                    .child(div().child(label))
                    // Pip meter (design-language.md §4): 8px circles,
                    // filled = semantic color, empty = border_strong ring.
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .items_center()
                            .children(pips.chars().map(|c| {
                                div()
                                    .size(gpui::px(8.))
                                    .rounded_full()
                                    .when(c == '\u{25cf}', |d| d.bg(pip_color))
                                    .when(c != '\u{25cf}', |d| {
                                        d.border_1().border_color(theme::border_strong())
                                    })
                            })),
                    )
                    .child(div().text_color(theme::muted()).child(left)),
            )
            .into_any_element()
    }

    fn abilities_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        self.section_frame(
            None,
            SCORE_ROWS
                .iter()
                .enumerate()
                .map(|(i, score)| self.row(i, ability_row_text(c, *score), cx))
                .collect::<Vec<_>>(),
            vec![],
        )
    }

    fn skills_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let skills: Vec<_> = Skill::ALL
            .iter()
            .enumerate()
            .map(|(i, skill)| {
                let prof = c.skills.proficiencies.contains(*skill);
                let total = c.skill_check(skill);
                self.row_gutter(
                    i,
                    Some((
                        if prof { "\u{25c6}" } else { "\u{25c7}" },
                        if prof {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    skill.to_string(),
                    vec![
                        div()
                            .text_color(theme::text())
                            .child(format!("{total:+}"))
                            .into_any_element(),
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(format!("({})", c.skills.score_for(skill)))
                            .into_any_element(),
                    ],
                    cx,
                )
            })
            .collect();
        let saves: Vec<_> = SCORE_ROWS
            .iter()
            .enumerate()
            .map(|(i, score)| {
                let on = match score {
                    Score::Str => c.saving_throws.str,
                    Score::Dex => c.saving_throws.dex,
                    Score::Con => c.saving_throws.con,
                    Score::Int => c.saving_throws.int,
                    Score::Wis => c.saving_throws.wis,
                    Score::Cha => c.saving_throws.cha,
                };
                self.row_gutter(
                    18 + i,
                    Some((
                        if on { "\u{25c6}" } else { "\u{25c7}" },
                        if on {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    format!("{score} save"),
                    Vec::new(),
                    cx,
                )
            })
            .collect();
        let profs: Vec<_> = PROF_LABELS
            .iter()
            .enumerate()
            .map(|(i, (label, kind))| {
                let on = match kind {
                    ProfKind::Armor(a) => c.proficiencies.armor.contains(*a),
                    ProfKind::Weapon(w) => c.proficiencies.weapons.contains(*w),
                };
                self.row_gutter(
                    24 + i,
                    Some((
                        if on { "\u{25c6}" } else { "\u{25c7}" },
                        if on {
                            theme::accent()
                        } else {
                            theme::border_strong()
                        },
                    )),
                    label.to_string(),
                    Vec::new(),
                    cx,
                )
            })
            .collect();
        let mut rows = skills;
        rows.push(
            div()
                .mt_2()
                .text_sm()
                .text_color(theme::dim())
                .child("SAVING THROWS")
                .into_any_element(),
        );
        rows.extend(saves);
        rows.push(
            div()
                .mt_2()
                .text_sm()
                .text_color(theme::dim())
                .child("PROFICIENCIES")
                .into_any_element(),
        );
        rows.extend(profs);
        self.section_frame(
            None,
            rows,
            vec![
                div()
                    .px_2()
                    .pb_1()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(if c.proficiencies.specific.is_empty() {
                        "specific: —".to_string()
                    } else {
                        format!(
                            "specific: {}",
                            c.proficiencies
                                .specific
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
                    .into_any_element(),
            ],
        )
    }

    /// Slot meters (classic + pact), sorted by level then pact-last.
    fn slot_rows(&self) -> Vec<(String, i64, bool)> {
        let mut out: Vec<(String, i64, bool)> = self
            .doc
            .character
            .meters
            .meters
            .keys()
            .filter_map(|name| {
                let (pact, rest) = match name.strip_prefix("pact_slot_") {
                    Some(l) => (true, l),
                    None => (false, name.strip_prefix("spell_slot_")?),
                };
                Some((name.clone(), rest.parse().unwrap_or(0), pact))
            })
            .collect();
        out.sort_by_key(|(_, l, pact)| (*l, *pact));
        out
    }

    /// Spell names sorted by (level, name) — the row order after the slots.
    fn spell_rows(&self) -> Vec<(String, i64)> {
        let mut out: Vec<(String, i64)> = self
            .doc
            .character
            .spells
            .spells
            .iter()
            .map(|(name, s)| (name.clone(), s.level))
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
        out
    }

    fn toggle_spell_row(&mut self, cx: &mut Context<Self>) {
        let Some((name, _)) = self.spell_rows().get(self.sel).cloned() else {
            return;
        };
        let prepared_caster = matches!(
            self.doc.character.casting_mechanic(),
            Some(CastingMechanic::Prepared) | Some(CastingMechanic::PreparedWithSpellbook)
        );
        if !prepared_caster {
            self.report("spontaneous caster: no prepared toggles", cx);
            return;
        }
        self.doc.edit(|c| {
            if let Some(s) = c.spells.spells.get_mut(&name) {
                s.prepared = !s.prepared;
            }
        });
        let prep = self.doc.character.spells.spells[&name].prepared;
        self.report(
            format!("{name} {}", if prep { "prepared" } else { "unprepared" }),
            cx,
        );
    }

    /// `t` in Spells: spend a slot, start concentration if the spell needs it.
    fn cast_spell(&mut self, cx: &mut Context<Self>) {
        let spells = self.spell_rows();
        let Some((name, level)) = spells.get(self.sel).cloned() else {
            return;
        };
        let (conc, dc) = {
            let s = &self.doc.character.spells.spells[&name];
            (s.concentration, self.doc.character.save_dc())
        };
        // Which meter the cast WILL drain (spend_spell_slot prefers spell
        // before pact) — recorded on success so `z` restores the right one.
        let spell_name = format!("spell_slot_{level}");
        let drained = if level > 0
            && self
                .doc
                .character
                .meters
                .meters
                .get(&spell_name)
                .is_some_and(|m| m.check())
        {
            spell_name
        } else {
            format!("pact_slot_{level}")
        };
        let cast = self.doc.try_edit(|c| {
            if level > 0 && !c.spend_spell_slot(level) {
                return Err(());
            }
            if conc {
                c.start_concentration(&name, dc);
            }
            Ok(())
        });
        if cast.is_ok() && level > 0 {
            self.last_cast_slot = Some(drained);
        }
        if cast.is_ok() {
            self.report(
                format!(
                    "cast {name}{}",
                    if conc {
                        format!(" — concentrating (DC {dc})")
                    } else {
                        String::new()
                    }
                ),
                cx,
            );
        } else {
            self.report(format!("no L{level} slots left for {name}"), cx);
        }
    }

    /// CANTRIPS / LEVEL n group header (design-language.md §5): the
    /// level's slot meters merge into the header — right-aligned pip
    /// circles + `(left/total)` counter — instead of living as rows.
    fn spell_header(&self, level: i64, slots: &[(String, i64, bool)]) -> AnyElement {
        let title = if level == 0 {
            "CANTRIPS".to_string()
        } else {
            format!("LEVEL {level}")
        };
        let meters: Vec<&(String, i64, bool)> =
            slots.iter().filter(|(_, l, _)| *l == level).collect();
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight(600.))
                    .text_color(theme::muted())
                    .child(title),
            )
            .when(!meters.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .children(meters.into_iter().map(|(name, _, pact)| {
                            let Some(m) = self.doc.character.meters.meters.get(name) else {
                                return div().into_any_element();
                            };
                            let left = m.slot_number - m.spent;
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .when(*pact, |d| {
                                    d.child(
                                        div().text_xs().text_color(theme::muted()).child("pact"),
                                    )
                                })
                                .children((0..m.slot_number).map(|k| {
                                    div()
                                        .size(gpui::px(8.))
                                        .rounded_full()
                                        .when(k < left, |d| d.bg(theme::arcane()))
                                        .when(k >= left, |d| {
                                            d.border_1().border_color(theme::border_strong())
                                        })
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::muted())
                                        .child(format!("({left}/{})", m.slot_number)),
                                )
                                .into_any_element()
                        })),
                )
            })
            .into_any_element()
    }

    fn spells_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let prepared_caster = matches!(
            c.casting_mechanic(),
            Some(CastingMechanic::Prepared) | Some(CastingMechanic::PreparedWithSpellbook)
        );
        let slots = self.slot_rows();
        let spells = self.spell_rows();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut prev_level: Option<i64> = None;
        for (j, (name, level)) in spells.iter().enumerate() {
            if prev_level != Some(*level) {
                prev_level = Some(*level);
                rows.push(self.spell_header(*level, &slots));
            }
            let s = &c.spells.spells[name];
            let mark = if *level == 0 {
                "c"
            } else if prepared_caster {
                if s.prepared { "P" } else { "-" }
            } else {
                "k"
            };
            let mut trailing = Vec::new();
            // Saving-throw spells get their own pill (the corpus dc_type
            // lands in SpellType::Saving on the sheet spell).
            if let blackletter_types::sheet::spells::SpellType::Saving { dc_type, .. } =
                s.spell_type
            {
                trailing.push(Self::pill(format!("{dc_type} save"), theme::arcane()));
            }
            if s.concentration {
                trailing.push(Self::pill("conc".into(), theme::warn()));
            }
            if s.ritual {
                trailing.push(Self::pill("ritual".into(), theme::arcane()));
            }
            rows.push(self.row_gutter(
                j,
                Some((
                    mark,
                    match mark {
                        "P" => theme::good(),
                        "c" => theme::arcane(),
                        _ => theme::subtext(),
                    },
                )),
                name.clone(),
                trailing,
                cx,
            ));
            if self.expanded == Some((Section::Spells, j)) {
                rows.push(Self::drawer(("spell-desc", j), s.desc.clone()));
            }
        }
        let mech = match c.casting_mechanic() {
            Some(CastingMechanic::Prepared) => "prepared",
            Some(CastingMechanic::PreparedWithSpellbook) => "prepared (spellbook)",
            Some(CastingMechanic::Known) => "known",
            None => "no spellcasting",
        };
        // Casting subheader (design-language.md §5): mono stats left,
        // legend muted right.
        self.section_frame(
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(design::MONO)
                            .text_sm()
                            .child(format!("casting: {mech}  save DC {}", c.save_dc())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::muted())
                            .child("[P] prepared  [k] known  [c] cantrip"),
                    )
                    .into_any_element(),
            ),
            rows,
            vec![],
        )
    }

    /// The fifteen SRD conditions (PHB appendix A), in a fixed picker order.
    const KIND_ROWS: [ConditionKind; 15] = [
        ConditionKind::Blinded,
        ConditionKind::Charmed,
        ConditionKind::Deafened,
        ConditionKind::Exhaustion,
        ConditionKind::Frightened,
        ConditionKind::Grappled,
        ConditionKind::Incapacitated,
        ConditionKind::Invisible,
        ConditionKind::Paralyzed,
        ConditionKind::Petrified,
        ConditionKind::Poisoned,
        ConditionKind::Prone,
        ConditionKind::Restrained,
        ConditionKind::Stunned,
        ConditionKind::Unconscious,
    ];

    fn custom_count(&self) -> usize {
        self.doc
            .character
            .conditions
            .conditions
            .iter()
            .filter(|c| matches!(c.kind, ConditionKind::Custom(_)))
            .count()
    }

    fn condition_rows(&self) -> usize {
        self.custom_count() + Self::KIND_ROWS.len()
    }

    fn toggle_condition_row(&mut self, cx: &mut Context<Self>) {
        let customs = self.custom_count();
        if self.sel < customs {
            let victim = self
                .doc
                .character
                .conditions
                .conditions
                .iter()
                .filter(|c| matches!(c.kind, ConditionKind::Custom(_)))
                .nth(self.sel)
                .map(|c| c.kind.to_string())
                .unwrap_or_default();
            let mut i = 0;
            self.doc.edit(|c| {
                c.conditions.conditions.retain(|cond| {
                    if matches!(cond.kind, ConditionKind::Custom(_)) {
                        i += 1;
                        i - 1 != self.sel
                    } else {
                        true
                    }
                });
            });
            self.report(format!("removed {victim}"), cx);
            self.sel = self.sel.min(self.condition_rows().saturating_sub(1));
            return;
        }
        let kind = Self::KIND_ROWS[self.sel - customs].clone();
        let active = self
            .doc
            .character
            .conditions
            .conditions
            .iter()
            .any(|c| c.kind == kind);
        if active {
            self.doc.edit(|c| {
                c.conditions.conditions.retain(|cond| cond.kind != kind);
            });
            self.report(format!("{kind} ended"), cx);
        } else {
            // Persist the SRD text on the applied condition so the
            // fold-out (enter) has something to read even without the
            // corpus in memory later.
            let desc = self
                .corpus
                .as_ref()
                .and_then(|k| {
                    k.conditions
                        .iter()
                        .find(|db| db.name == kind.to_string())
                        .map(|db| db.desc.join("\n"))
                })
                .unwrap_or_default();
            let added = self.doc.edit_return(|c| {
                c.add_condition(Condition {
                    kind: kind.clone(),
                    desc,
                    duration: -1,
                })
            });
            self.report(
                if added {
                    format!("{kind} applied (until removed)")
                } else {
                    format!("{kind}: immune")
                },
                cx,
            );
        }
    }

    fn adjust_condition_duration(&mut self, delta: i64, cx: &mut Context<Self>) {
        let customs = self.custom_count();
        let is_custom = self.sel < customs;
        let idx_target = if is_custom {
            self.doc
                .character
                .conditions
                .conditions
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c.kind, ConditionKind::Custom(_)))
                .nth(self.sel)
                .map(|(i, _)| i)
        } else {
            let kind = Self::KIND_ROWS[self.sel - customs].clone();
            self.doc
                .character
                .conditions
                .conditions
                .iter()
                .position(|c| c.kind == kind)
        };
        let Some(i) = idx_target else { return };
        self.doc.edit(move |c| {
            let cond = &mut c.conditions.conditions[i];
            if delta > 0 {
                // +/- on an indefinite (-1) condition starts a round timer.
                cond.duration = if cond.duration < 0 {
                    delta as i32
                } else {
                    cond.duration + delta as i32
                };
            } else {
                cond.duration = (cond.duration + delta as i32).max(0);
            }
        });
        let dur = self.doc.character.conditions.conditions[i].duration;
        self.report(
            format!(
                "{} duration {dur}",
                self.doc.character.conditions.conditions[i].kind
            ),
            cx,
        );
    }

    /// Fold-out text for a condition kind: the stored description on the
    /// applied condition first, then the SRD corpus entry, so every
    /// condition row can be read in place (user ask 2026-11-29).
    fn condition_desc(&self, kind: &ConditionKind) -> String {
        if let Some(c) = self
            .doc
            .character
            .conditions
            .conditions
            .iter()
            .find(|c| &c.kind == kind)
            && !c.desc.is_empty()
        {
            return c.desc.clone();
        }
        if let Some(db) = self
            .corpus
            .as_ref()
            .and_then(|k| k.conditions.iter().find(|db| db.name == kind.to_string()))
        {
            return db.desc.join("\n");
        }
        "(no stored description — the SRD entry has none either)".to_string()
    }

    fn conditions_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let mut rows: Vec<_> = Vec::new();
        for (i, cond) in c
            .conditions
            .conditions
            .iter()
            .filter(|cond| matches!(cond.kind, ConditionKind::Custom(_)))
            .enumerate()
        {
            rows.push(self.row_gutter(
                i,
                Some(("\u{25cf}", theme::warn())),
                cond.kind.to_string(),
                vec![div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(format!("{} rd", cond.duration))
                    .into_any_element()],
                cx,
            ));
            if self.expanded == Some((Section::Conditions, i)) {
                rows.push(Self::drawer(
                    ("cond-desc", i),
                    self.condition_desc(&cond.kind),
                ));
            }
        }
        let customs = rows.len();
        for (j, kind) in Self::KIND_ROWS.iter().enumerate() {
            let i = customs + j;
            let active = c
                .conditions
                .conditions
                .iter()
                .any(|cond| &cond.kind == kind);
            let detail = if active {
                let dur = c
                    .conditions
                    .conditions
                    .iter()
                    .find(|cond| &cond.kind == kind)
                    .map_or(0, |cond| cond.duration);
                format!("  (active, duration {dur})")
            } else {
                String::new()
            };
            rows.push(self.row_gutter(
                i,
                active.then(|| ("\u{25cf}", theme::warn())),
                kind.to_string(),
                if detail.is_empty() {
                    Vec::new()
                } else {
                    vec![
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(detail.trim_start().to_string())
                            .into_any_element(),
                    ]
                },
                cx,
            ));
            if self.expanded == Some((Section::Conditions, i)) {
                rows.push(Self::drawer(("cond-desc", i), self.condition_desc(kind)));
            }
        }
        self.section_frame(None, rows, vec![])
    }

    /// Inventory rows: the character's items, sorted by name.
    fn item_rows(&self) -> Vec<(String, i32, bool)> {
        self.doc
            .character
            .inventory
            .0
            .iter()
            .map(|(name, it)| (name.clone(), it.quantity, it.equipped))
            .collect()
    }

    // ---- Purse (currency design 2026-12-13) ----

    /// Five coin rows, then a GEMS & ART OBJECTS group (rows + an add
    /// action row). Group headers paint as scroll children, counted in
    /// `scroll_child`.
    const COIN_ROWS: usize = 5;

    fn purse_rows(&self) -> usize {
        Self::COIN_ROWS + self.doc.character.purse.treasures.len() + 1
    }

    /// The coin under a row index (None on gem rows).
    fn purse_coin_at(&self, sel: usize) -> Option<blackletter_types::sheet::purse::Coin> {
        use blackletter_types::sheet::purse::Coin;
        Coin::DESC.get(sel).copied()
    }

    fn purse_section(&self, cx: &mut Context<Self>) -> AnyElement {
        use blackletter_types::sheet::purse::Coin;
        let c = &self.doc.character;
        let purse = &c.purse;
        let gp_each = |cp: i64| format!("{:.2} gp", cp as f64 / 100.0);
        let mut rows: Vec<_> = Vec::new();
        for (i, coin) in Coin::DESC.iter().enumerate() {
            let n = purse.count(*coin);
            let dim = n == 0;
            let value = if dim {
                "—".to_string()
            } else {
                gp_each(n * coin.cp_value())
            };
            let mut trailing = vec![
                div()
                    .font_family(design::MONO)
                    .text_sm()
                    .text_color(if dim { theme::dim() } else { theme::text() })
                    .w(gpui::px(72.))
                    .text_right()
                    .child(n.to_string())
                    .into_any_element(),
            ];
            trailing.push(
                div()
                    .font_family(design::MONO)
                    .text_xs()
                    .text_color(theme::muted())
                    .w(gpui::px(84.))
                    .text_right()
                    .child(value)
                    .into_any_element(),
            );
            let mut r = self
                .row_gutter(
                    i,
                    Some((
                        coin.label(),
                        if *coin == Coin::Gp {
                            theme::accent()
                        } else if dim {
                            theme::dim()
                        } else {
                            theme::muted()
                        },
                    )),
                    coin.name().to_string(),
                    trailing,
                    cx,
                )
                .into_any_element();
            if dim {
                r = div().child(r).text_color(theme::dim()).into_any_element();
            }
            rows.push(r);
        }
        // GEMS & ART OBJECTS group.
        rows.push(Self::group_header("GEMS & ART OBJECTS"));
        for (j, t) in purse.treasures.iter().enumerate() {
            let i = Self::COIN_ROWS + j;
            let armed = self.armed_delete == Some(i);
            let label = format!(
                "{}{}",
                t.name,
                if armed { "  (D again to delete)" } else { "" }
            );
            let trailing = vec![
                div()
                    .font_family(design::MONO)
                    .text_sm()
                    .text_color(theme::text())
                    .w(gpui::px(72.))
                    .text_right()
                    .child(format!("{}x", t.qty))
                    .into_any_element(),
                div()
                    .font_family(design::MONO)
                    .text_xs()
                    .text_color(theme::muted())
                    .w(gpui::px(84.))
                    .text_right()
                    .child(gp_each(t.value_cp))
                    .into_any_element(),
            ];
            rows.push(self.row_gutter(i, None, label, trailing, cx));
        }
        rows.push(self.action_row(self.purse_rows() - 1, "add gem / art object (n)".into(), cx));
        // Subheader (mirrors the Spells casting bar): live totals left,
        // the SRD exchange table right.
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_1()
            .child(div().font_family(design::MONO).text_sm().child(format!(
                "total: {}   coins: {} ({:.1} lb)",
                gp_each(purse.total_cp()),
                purse.coin_count(),
                purse.weight_lb()
            )))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child("1 pp = 10 gp = 2 ep = 10 sp = 100 cp"),
            );
        // LEDGER footer: the last transactions (dice-tray log style).
        let ledger: Vec<_> = purse
            .ledger
            .iter()
            .rev()
            .take(5)
            .map(|e| {
                let (mark, color) = match e.delta_cp.cmp(&0) {
                    std::cmp::Ordering::Greater => {
                        (format!("+{}", gp_each(e.delta_cp)), theme::good())
                    }
                    std::cmp::Ordering::Less => {
                        (format!("-{}", gp_each(-e.delta_cp)), theme::danger())
                    }
                    std::cmp::Ordering::Equal => ("⇄".to_string(), theme::muted()),
                };
                div()
                    .flex()
                    .gap_2()
                    .font_family(design::MONO)
                    .text_xs()
                    .child(div().w(gpui::px(96.)).text_color(color).child(mark))
                    .child(
                        div()
                            .text_color(theme::subtext())
                            .truncate()
                            .child(e.note.clone()),
                    )
            })
            .collect();
        let footers = if ledger.is_empty() {
            vec![]
        } else {
            vec![
                div()
                    .border_t_1()
                    .border_color(theme::border())
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_col()
                    .gap_0()
                    .child(div().text_xs().text_color(theme::dim()).child("LEDGER"))
                    .children(ledger)
                    .into_any_element(),
            ]
        };
        self.section_frame(Some(header.into_any_element()), rows, footers)
    }

    /// +/- on a coin row nudges that denomination (GM handout); on a
    /// gem row nudges its quantity; on the add row, no-op.
    fn purse_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        if let Some(coin) = self.purse_coin_at(self.sel) {
            self.doc.edit(|c| c.purse.add(coin, delta, "Nudge"));
            self.report(
                format!("{} {}", coin.label(), self.doc.character.purse.display()),
                cx,
            );
            return;
        }
        let gem_idx = self.sel - Self::COIN_ROWS;
        if gem_idx < self.doc.character.purse.treasures.len() {
            let name = self.doc.character.purse.treasures[gem_idx].name.clone();
            self.doc.edit(|c| c.purse.add_treasure(&name, delta, 0));
            self.report(format!("{name} x{}", delta.max(0) + 1), cx);
        }
    }

    /// space on a coin row breaks one coin down a step (the coinage
    /// ritual); on a gem add row, opens the gem prompt.
    fn purse_activate(&mut self, cx: &mut Context<Self>) {
        if let Some(coin) = self.purse_coin_at(self.sel) {
            let res = self.doc.try_edit(|c| c.purse.break_down(coin));
            match res {
                Ok(()) => self.report(
                    format!("{} -> {}", coin.label(), self.doc.character.purse.display()),
                    cx,
                ),
                Err(e) => self.report(e.to_string(), cx),
            }
            return;
        }
        if self.sel == self.purse_rows() - 1 {
            self.field = Some((FieldTarget::NewGem, Field::new("")));
            self.report(
                "gem / art object — 'name 50gp' (qty xN, value in gp/sp/cp)",
                cx,
            );
        }
    }

    fn consolidate_purse(&mut self, cx: &mut Context<Self>) {
        let moved = self.doc.edit_return(|c| c.purse.consolidate_all());
        if moved > 0 {
            self.report(
                format!("consolidated — {}", self.doc.character.purse.display()),
                cx,
            );
        } else {
            self.report("nothing to consolidate", cx);
        }
    }

    fn sell_gem(&mut self, cx: &mut Context<Self>) {
        let gem_idx = self.sel.saturating_sub(Self::COIN_ROWS);
        if gem_idx >= self.doc.character.purse.treasures.len() {
            self.report("s sells a gem / art object row", cx);
            return;
        }
        let sold = self.doc.edit_return(|c| c.purse.sell_treasure(gem_idx));
        match sold {
            Some(cp) => self.report(
                format!(
                    "sold for {} — {}",
                    cp as f64 / 100.0,
                    self.doc.character.purse.display()
                ),
                cx,
            ),
            None => self.report("nothing to sell", cx),
        }
        if self.sel >= self.purse_rows() {
            self.sel = self.purse_rows().saturating_sub(1);
        }
    }

    fn delete_gem(&mut self, cx: &mut Context<Self>) {
        let gem_idx = self.sel.saturating_sub(Self::COIN_ROWS);
        if gem_idx >= self.doc.character.purse.treasures.len() {
            self.report("D deletes gem / art object rows (twice)", cx);
            return;
        }
        if self.armed_delete != Some(self.sel) {
            self.armed_delete = Some(self.sel);
            self.report("D again to delete the gem", cx);
            return;
        }
        self.armed_delete = None;
        let name = self.doc.character.purse.treasures[gem_idx].name.clone();
        self.doc.edit(|c| {
            c.purse.treasures.remove(gem_idx);
            c.purse.push_ledger(0, &format!("Removed {name}"));
        });
        self.report(format!("{name} removed (ctrl-z to undo)"), cx);
        if self.sel >= self.purse_rows() {
            self.sel = self.purse_rows().saturating_sub(1);
        }
    }

    /// Parse purse shorthand: bare number = the selected coin (or gp
    /// off the add row); '15g 5s', '2p 4g', '30cp' = explicit coins;
    /// a ';note' tail rides the ledger.
    fn parse_purse_amount(
        text: &str,
        default: blackletter_types::sheet::purse::Coin,
    ) -> Option<i64> {
        use blackletter_types::sheet::purse::Coin;
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if let Ok(n) = text.parse::<i64>() {
            return (n >= 0).then_some(n * default.cp_value());
        }
        let mut total = 0i64;
        let mut seen = false;
        for tok in text.split_whitespace() {
            let (num, coin) = match tok.chars().last() {
                Some('p') => (&tok[..tok.len() - 1], Coin::Pp),
                Some('g') => (&tok[..tok.len() - 1], Coin::Gp),
                Some('e') => (&tok[..tok.len() - 1], Coin::Ep),
                Some('s') => (&tok[..tok.len() - 1], Coin::Sp),
                Some('c') => (&tok[..tok.len() - 1], Coin::Cp),
                _ => return None,
            };
            let n: i64 = num.parse().ok()?;
            total += n * coin.cp_value();
            seen = true;
        }
        seen.then_some(total)
    }

    fn purse_note(text: &str) -> (&str, &str) {
        match text.split_once(';') {
            Some((amount, note)) => (amount.trim(), note.trim()),
            None => (text, ""),
        }
    }

    fn inventory_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<_> = Vec::new();
        for (i, (name, qty, equipped)) in self.item_rows().into_iter().enumerate() {
            let qty = if qty == 1 {
                String::new()
            } else {
                format!(" x{qty}")
            };
            rows.push(self.row_gutter(
                i,
                equipped.then(|| ("e", theme::good())),
                format!("{name}{qty}"),
                Vec::new(),
                cx,
            ));
            if self.expanded == Some((Section::Inventory, i)) {
                let desc = self
                    .doc
                    .character
                    .inventory
                    .0
                    .get(&name)
                    .map_or_else(String::new, |it| it.description.clone());
                rows.push(Self::drawer(("item-desc", i), desc));
            }
        }
        rows.push(self.action_row(self.item_rows().len(), "add item (space)".into(), cx));
        self.section_frame(
            Some(
                div()
                    .text_sm()
                    .child(format!(
                        "purse {}   items {}",
                        self.doc.character.purse.display(),
                        self.item_rows().len()
                    ))
                    .into_any_element(),
            ),
            rows,
            vec![],
        )
    }

    fn toggle_item_row(&mut self, cx: &mut Context<Self>) {
        if self.sel == self.doc.character.inventory.0.len() {
            self.field = Some((FieldTarget::NewItem, Field::new("")));
            self.report("new item name — enter adds it", cx);
            return;
        }
        let Some((name, _, equipped)) = self.item_rows().get(self.sel).cloned() else {
            return;
        };
        let ok = self.doc.try_edit(|c| {
            if equipped {
                Ok::<_, ()>(c.unequip(&name))
            } else {
                Ok(c.equip(&name))
            }
        });
        match ok {
            Ok(true) => self.report(
                format!(
                    "{name} {}",
                    if equipped { "unequipped" } else { "equipped" }
                ),
                cx,
            ),
            _ => self.report("nothing changed", cx),
        }
    }

    /// Feature/feat/trait rows: name + effect summary.
    fn grant_rows(&self) -> Vec<(String, String)> {
        use std::fmt::Write as _;
        let c = &self.doc.character;
        let mut out = Vec::new();
        for f in c
            .features
            .inner
            .iter()
            .map(|f| (&f.name, &f.effects[..]))
            .chain(c.feats.iter().map(|f| {
                (
                    &f.name,
                    f.feature.as_ref().map_or(&[][..], |x| &x.effects[..]),
                )
            }))
            .chain(c.traits.iter().map(|t| {
                (
                    &t.name,
                    t.feature.as_ref().map_or(&[][..], |x| &x.effects[..]),
                )
            }))
        {
            // Prose (Custom) effects belong to the fold-out, not the row
            // header — the summary lists only mechanical effects.
            let mech: Vec<_> =
                f.1.iter()
                    .filter(|e| !matches!(e, Effect::Custom(_)))
                    .collect();
            let mut sum = String::new();
            for e in mech.iter().take(4) {
                if !sum.is_empty() {
                    sum.push_str("; ");
                }
                let _ = write!(sum, "{e}");
            }
            if mech.len() > 4 {
                let _ = write!(sum, " (+{})", mech.len() - 4);
            }
            out.push((f.0.clone(), sum));
        }
        out
    }

    // ---- Companions & minions --------------------------------------------------
    //
    // The rows are the sheet's `companions` entries and every number on
    // them is the engine's derived block (`CompanionStats::compute`) —
    // this view never re-derives a formula. Keys: space summons or
    // dismisses (and on an action row, casts the summoning spell), +/-
    // moves current hit points, m/M adds or releases a thrall (adding
    // one costs a casting), t cycles the caster's choice (a familiar's
    // spirit type, a drake's essence), g reshapes a spell-granted minion
    // into another form this caster may take, u/z spend and restore a
    // companion-scoped charge, enter reads the whole block.

    /// The companion rows on the sheet, in sheet order.
    fn companion_rows(&self) -> Vec<(String, String)> {
        self.doc
            .character
            .companions
            .companions
            .iter()
            .map(|k| (k.index.clone(), k.name.clone()))
            .collect()
    }

    /// One action row per summoning SPELL this caster could bring
    /// something with right now. The forms that share a spell are one
    /// choice — a familiar is one creature, not the whole list — so the
    /// row is per spell, and `g` reshapes what lands into any other form
    /// the caster is allowed to take.
    fn companion_cast_rows(&self) -> Vec<(String, String)> {
        let Some(corpus) = self.corpus.as_ref() else {
            return Vec::new();
        };
        let c = &self.doc.character;
        let held: Vec<&str> = c
            .companions
            .companions
            .iter()
            .filter_map(|k| k.spell.as_deref())
            .collect();
        let mut seen: Vec<&str> = Vec::new();
        let mut out: Vec<(String, String)> = Vec::new();
        for def in corpus.companions.iter() {
            let Some(spell) = def.spell.as_deref() else {
                continue;
            };
            if held.contains(&spell) || seen.contains(&spell) {
                continue;
            }
            if !blackletter_types::build::companion_available(corpus, c, def) {
                continue;
            }
            seen.push(spell);
            let name = corpus
                .spell(spell)
                .map_or_else(|| spell.to_string(), |s| s.name.clone());
            out.push((spell.to_string(), format!("cast {name} — bring a form")));
        }
        out
    }

    fn companion_def(
        &self,
        index: &str,
    ) -> Option<&blackletter_types::database::companion::DatabaseCompanion> {
        self.corpus.as_ref()?.companion(index)
    }

    fn companion_stats(&self, index: &str) -> Option<CompanionStats> {
        let def = self.companion_def(index)?;
        let k = self.doc.character.companions.get(index)?;
        Some(CompanionStats::compute(
            self.corpus.as_ref()?,
            def,
            k,
            &self.doc.character,
        ))
    }

    fn companions_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.companion_rows();
        let mut out: Vec<AnyElement> = Vec::new();
        for (i, (index, name)) in rows.iter().enumerate() {
            let entry = self.doc.character.companions.get(index);
            let count = entry.map_or(1, |k| k.count);
            let summoned = entry.is_some_and(|k| k.summoned);
            let suffix = if count > 1 {
                format!(" x{count}")
            } else {
                String::new()
            };
            // Charges ride the row: the Features tab shows its pips
            // without a fold-out, and a summon limit the owner can't
            // see is a summon limit the owner will forget.
            let charges = match entry {
                Some(k) if !k.meters.meters.is_empty() => {
                    let mut names: Vec<&String> = k.meters.meters.keys().collect();
                    names.sort();
                    names
                        .iter()
                        .map(|n| {
                            let m = &k.meters.meters[*n];
                            format!(
                                " · {n} {}/{}",
                                m.slot_number.saturating_sub(m.spent),
                                m.slot_number
                            )
                        })
                        .collect::<String>()
                }
                _ => String::new(),
            };
            let (label, pills) = match self.companion_stats(index) {
                Some(st) => {
                    let down = st.hp_current <= 0;
                    let hurt = st.hp_current < st.hp_max;
                    let hp_color = if down {
                        theme::danger()
                    } else if hurt {
                        theme::warn()
                    } else {
                        theme::good()
                    };
                    (
                        format!("{name}{suffix}{charges} — AC {}", st.ac),
                        vec![
                            Self::pill(format!("{} hp", st.hp_current), hp_color),
                            Self::pill(format!("{} {}", st.size, st.creature_type), theme::muted()),
                            Self::pill(
                                if summoned { "on the field" } else { "away" }.to_string(),
                                if summoned {
                                    theme::accent()
                                } else {
                                    theme::dim()
                                },
                            ),
                        ],
                    )
                }
                None => (name.clone(), Vec::new()),
            };
            out.push(self.row_gutter(
                i,
                summoned.then_some(("s", theme::accent())),
                label,
                pills,
                cx,
            ));
            if self.expanded == Some((Section::Companions, i)) {
                out.push(Self::drawer(
                    ("companion-block", i),
                    self.companion_drawer(index),
                ));
            }
        }
        for (j, (_, label)) in self.companion_cast_rows().into_iter().enumerate() {
            out.push(self.action_row(rows.len() + j, label, cx));
        }
        let on_field = self
            .doc
            .character
            .companions
            .companions
            .iter()
            .filter(|k| k.summoned)
            .count();
        self.section_frame(
            Some(
                div()
                    .text_sm()
                    .child(format!(
                        "companions {}   on the field {}",
                        rows.len(),
                        on_field
                    ))
                    .into_any_element(),
            ),
            out,
            vec![],
        )
    }

    /// The full block: the SRD numbers the engine derives, the command
    /// rule in words, the meters, and the actions this companion has at
    /// the owner's current level.
    fn companion_drawer(&self, index: &str) -> String {
        use std::fmt::Write as _;
        let Some(corpus) = self.corpus.as_ref() else {
            return "corpus unavailable — no numbers to show".to_string();
        };
        let Some(def) = self.companion_def(index) else {
            return format!("no corpus definition row for {index:?}");
        };
        let Some(k) = self.doc.character.companions.get(index) else {
            return String::new();
        };
        let c = &self.doc.character;
        let st = CompanionStats::compute(corpus, def, k, c);
        let signed = |n: i64| {
            if n < 0 {
                format!("{n}")
            } else {
                format!("+{n}")
            }
        };
        let mut s = String::new();
        let mut speeds = vec![format!("walk {} ft.", st.speed)];
        for (word, v) in [("fly", st.fly), ("swim", st.swim), ("climb", st.climb)] {
            if let Some(v) = v {
                speeds.push(format!("{word} {v} ft."));
            }
        }
        let _ = writeln!(
            s,
            "{} {} · AC {} · {} of {} hp · {}",
            st.size,
            st.creature_type,
            st.ac,
            st.hp_current,
            st.hp_max,
            speeds.join(", ")
        );
        let _ = writeln!(
            s,
            "abilities {}   passive Perception {}",
            st.ability_scores
                .iter()
                .map(|(sc, v)| format!("{sc} {v}"))
                .collect::<Vec<_>>()
                .join(" "),
            st.passive_perception
        );
        if !st.saves.is_empty() {
            let _ = writeln!(
                s,
                "saves {}",
                st.saves
                    .iter()
                    .map(|(sc, v)| format!("{sc} {}", signed(*v)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        if !st.skills.is_empty() {
            let _ = writeln!(
                s,
                "skills {}",
                st.skills
                    .iter()
                    .map(|(sk, v)| format!("{sk} {}", signed(*v)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        if st.darkvision_ft > 0 {
            let _ = writeln!(s, "darkvision {} ft.", st.darkvision_ft);
        }
        if !st.damage_immunities.is_empty() {
            let _ = writeln!(
                s,
                "immune to {} damage",
                st.damage_immunities
                    .iter()
                    .map(|d| format!("{d:?}").to_lowercase())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !st.condition_immunities.is_empty() {
            let _ = writeln!(
                s,
                "can't be {} ",
                st.condition_immunities
                    .iter()
                    .map(|k| k.to_string().to_lowercase())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if def.primal_bond {
            let _ = writeln!(
                s,
                "primal bond: add your proficiency bonus to any check or save it makes"
            );
        }
        if def.cannot_attack {
            let _ = writeln!(
                s,
                "it can't attack, but it can take other actions as normal"
            );
        }
        let _ = writeln!(s, "command: {}", Self::command_words(&def.command));
        if let Some(sum) = &def.summon {
            let cost = match sum.action {
                blackletter_types::database::companion::ActionKind::Action => "an action",
                blackletter_types::database::companion::ActionKind::Bonus => "a bonus action",
                blackletter_types::database::companion::ActionKind::Reaction => "a reaction",
                blackletter_types::database::companion::ActionKind::Special => "no action cost",
            };
            let _ = writeln!(
                s,
                "summoning: {cost} within {} ft.{}",
                sum.range_ft,
                sum.meter
                    .as_ref()
                    .map_or_else(String::new, |m| format!(" (spends {m})"))
            );
        }
        let mut meters: Vec<&String> = k.meters.meters.keys().collect();
        meters.sort();
        for name in meters {
            let m = &k.meters.meters[name];
            let gate = blackletter_types::sheet::companion::meter_gate(def, name)
                .map_or_else(String::new, |at| format!(", {} {}+", def.class.index, at));
            let _ = writeln!(
                s,
                "{name}: {}/{} charges ({}{})",
                m.slot_number.saturating_sub(m.spent),
                m.slot_number,
                if m.restore.long_rest {
                    "long rest"
                } else if m.restore.short_rest {
                    "short rest"
                } else {
                    "no rest reset"
                },
                gate
            );
        }
        for a in blackletter_types::sheet::companion::actions_available(corpus, def, k, c) {
            let cost = match a.kind {
                blackletter_types::database::companion::ActionKind::Action => "",
                blackletter_types::database::companion::ActionKind::Bonus => " (bonus)",
                blackletter_types::database::companion::ActionKind::Reaction => " (reaction)",
                blackletter_types::database::companion::ActionKind::Special => "",
            };
            let mut parts: Vec<String> = Vec::new();
            if let Some(f) = &a.to_hit {
                parts.push(format!("{} to hit", signed(CompanionStats::eval(f, k, c))));
            }
            let dmg = a
                .damage
                .iter()
                .map(|d| {
                    let bonus = CompanionStats::eval(&d.bonus, k, c);
                    let dice = if d.dice.is_empty() {
                        String::new()
                    } else {
                        d.dice.clone()
                    };
                    let extra = if bonus == 0 || d.dice.is_empty() {
                        String::new()
                    } else {
                        signed(bonus)
                    };
                    let kind = d.damage_type.map_or_else(String::new, |t| {
                        format!(" {}", format!("{t:?}").to_lowercase())
                    });
                    let forced = if d.save.is_some() {
                        "target saves, otherwise "
                    } else {
                        ""
                    };
                    format!("{forced}{dice}{extra}{kind}")
                })
                .collect::<Vec<_>>()
                .join(" or ");
            if !dmg.is_empty() {
                parts.push(dmg);
            }
            let spent = a
                .meter
                .as_ref()
                .map_or_else(String::new, |m| format!(" [spends {m}]"));
            let _ = writeln!(
                s,
                "{}:{} {}",
                a.name,
                cost.trim(),
                [parts.join(", "), spent.trim().to_string()]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        for t in &def.traits {
            let _ = writeln!(s, "{} — {}", t.name, t.desc);
        }
        s.trim_end().to_string()
    }

    /// The command rule in a player's words, straight from the SRD
    /// phrasing the rule variant encodes.
    fn command_words(rule: &blackletter_types::database::companion::CommandRule) -> String {
        use blackletter_types::database::companion::CommandRule as C;
        match rule {
            C::LeashAfterOwner => "shares your initiative and acts right after you; it Dodges unless you spend a bonus action on your turn to command it, and acts freely while you are incapacitated".to_string(),
            C::OwnInitiative => "rolls its own initiative and acts on its own turn".to_string(),
            C::BonusActionCommand { range_ft } => format!(
                "rolls its own initiative; a bonus action on your turn commands any or all of them within {range_ft} ft., the same command to each. Uncommanded, it defends itself"
            ),
        }
    }

    /// space: bring the creature out or send it away; on an action row,
    /// cast the summoning spell. A concentration summoning follows the
    /// sheet's concentration — the engine decides, and the row reports
    /// what it decided.
    fn toggle_companion_row(&mut self, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — companions are inert without it", cx);
            return;
        };
        let rows = self.companion_rows();
        if self.sel >= rows.len() {
            let Some((spell, _)) = self
                .companion_cast_rows()
                .get(self.sel - rows.len())
                .cloned()
            else {
                return;
            };
            self.cast_companion_spell(&spell, &corpus, cx);
            return;
        }
        let Some((index, name)) = rows.get(self.sel).cloned() else {
            return;
        };
        let bring = !self
            .doc
            .character
            .companions
            .get(&index)
            .is_some_and(|k| k.summoned);
        let (index_in, corpus_in) = (index.clone(), corpus.clone());
        let res = self.doc.try_edit(move |c| {
            let k = c
                .companions
                .get_mut(&index_in)
                .ok_or_else(|| anyhow::anyhow!("no companion {index_in:?} on this sheet"))?;
            k.summoned = bring;
            blackletter_types::build::refresh_companions(&corpus_in, c);
            Ok::<_, anyhow::Error>(())
        });
        match res {
            Ok(()) => {
                let on = self
                    .doc
                    .character
                    .companions
                    .get(&index)
                    .is_some_and(|k| k.summoned);
                if self.doc.character.companions.get(&index).is_none() {
                    self.report(
                        format!("{name} is gone — the feature that granted it is gone"),
                        cx,
                    );
                } else {
                    self.report(
                        format!(
                            "{name} {}",
                            if on {
                                "is on the field"
                            } else {
                                "is dismissed (its hit points stay as they are)"
                            }
                        ),
                        cx,
                    );
                }
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    /// Cast the summoning spell for one form of it. The form that lands
    /// is the first this caster may take; `g` reshapes it into another.
    fn cast_companion_spell(&mut self, spell: &str, corpus: &Arc<Corpus>, cx: &mut Context<Self>) {
        let Some(def) = corpus
            .companions
            .iter()
            .filter(|d| d.spell.as_deref() == Some(spell))
            .filter(|d| {
                blackletter_types::build::companion_available(corpus, &self.doc.character, d)
            })
            .map(|d| (d.index.clone(), d.name.clone()))
            .next()
        else {
            self.report("no form of that spell is open to this character", cx);
            return;
        };
        let index = def.0.clone();
        let form_name = def.1.clone();
        let res = self
            .doc
            .try_edit(move |c| blackletter_types::build::cast_minion_spell(corpus, c, &index, 1));
        match res {
            Ok(count) => {
                let forms = corpus
                    .companions
                    .iter()
                    .filter(|d| d.spell.as_deref() == Some(spell))
                    .count();
                self.report(
                    format!(
                        "{} answers ({form_name}); {count} under your control{}",
                        corpus
                            .spell(spell)
                            .map_or_else(|| spell.to_string(), |s| s.name.clone()),
                        if forms > 1 {
                            " — g changes the form"
                        } else {
                            ""
                        }
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    /// +/- moves the creature's CURRENT hit points: `-` wounds it, `+`
    /// heals it. Wounds are stored as damage taken, so a level-up that
    /// grows the pool never erases them.
    fn companion_adjust(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(max) = self.companion_stats(&index).map(|st| st.hp_max) else {
            self.report(format!("{name} has no numbers without the corpus"), cx);
            return;
        };
        let index_in = index.clone();
        let healed = self.doc.try_edit(move |c| {
            let k = c
                .companions
                .get_mut(&index_in)
                .ok_or_else(|| anyhow::anyhow!("no companion {index_in:?}"))?;
            k.damage_taken = (k.damage_taken - delta).clamp(0, max);
            Ok::<_, anyhow::Error>(())
        });
        if let Err(e) = healed {
            self.report(e.to_string(), cx);
            return;
        }
        if let Some(st) = self.companion_stats(&index) {
            self.report(format!("{name}: {} of {} hp", st.hp_current, st.hp_max), cx);
        }
        cx.notify();
    }

    /// m/M: a horde grows or thins. Growing a spell-granted minion is
    /// another casting — the slot is spent and the cap is the spell's
    /// rule, not a UI limit.
    fn companion_count(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — companions are inert without it", cx);
            return;
        };
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let res = self.doc.try_edit(move |c| {
            if delta > 0 {
                blackletter_types::build::cast_minion_spell(&corpus, c, &index, 1)
            } else {
                blackletter_types::build::release_minion(&corpus, c, &index, 1)
            }
        });
        match res {
            Ok(count) => {
                if count == 0 {
                    self.report(
                        format!("{name} released — none left under your control"),
                        cx,
                    );
                    self.sel = self.sel.min(self.companion_rows().len().saturating_sub(1));
                } else {
                    self.report(format!("{name}: {count} under your control"), cx);
                }
            }
            Err(e) => self.report(e.to_string(), cx),
        }
        cx.notify();
    }

    /// t / T: the caster's choice, remade each casting. A familiar's
    /// spirit type (celestial, fey, fiend) or the drake's essence.
    fn companion_cycle_choice(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(def) = corpus.companion(&index) else {
            return;
        };
        if def.spirit_choice {
            const KINDS: [Option<&str>; 4] = [None, Some("Celestial"), Some("Fey"), Some("Fiend")];
            let current = self
                .doc
                .character
                .companions
                .get(&index)
                .and_then(|k| k.spirit_type.clone());
            let i = KINDS
                .iter()
                .position(|k| k.map(|s| s.to_string()) == current)
                .unwrap_or(0);
            let step = if back { KINDS.len() - 1 } else { 1 };
            let next = KINDS[(i + step) % KINDS.len()];
            let (corpus_in, index_in) = (corpus.clone(), index.clone());
            let res = self.doc.try_edit(move |c| {
                blackletter_types::build::choose_familiar_type(&corpus_in, c, &index_in, next)
            });
            match res {
                Ok(()) => {
                    let default_type = corpus
                        .companion(&index)
                        .map_or_else(|| "beast".to_string(), |d| d.creature_type.clone());
                    self.report(
                        format!("{name} is now a {}", next.unwrap_or(&default_type)),
                        cx,
                    );
                }
                Err(e) => self.report(e.to_string(), cx),
            }
            cx.notify();
            return;
        }
        let essence_driven = def.essence_determines_immunity
            || def
                .actions
                .iter()
                .any(|a| a.damage.iter().any(|d| d.essence));
        if !essence_driven {
            self.report(format!("{name} has no type for you to choose"), cx);
            return;
        }
        let all = DamageType::ALL;
        let current = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.essence);
        let i = all.iter().position(|d| Some(*d) == current).unwrap_or(0);
        let step = if back { all.len() - 1 } else { 1 };
        let next = all[(i + step) % all.len()];
        self.doc.edit(move |c| {
            if let Some(k) = c.companions.get_mut(&index) {
                k.essence = Some(next);
            }
        });
        self.report(format!("{name}'s essence: {next:?}"), cx);
        cx.notify();
    }

    /// g / G: recasting the summoning spell lets the creature "adopt a
    /// new form". Only forms this caster may take are offered — a
    /// wizard's familiar never becomes an imp. The new form brings its
    /// own hit point pool, so the old body's wounds go with it.
    fn on_swap_companion_form(
        &mut self,
        _: &SwapCompanionForm,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.swap_companion_form(false, cx);
    }

    fn on_swap_companion_form_back(
        &mut self,
        _: &SwapCompanionFormBack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.swap_companion_form(true, cx);
    }

    fn on_cycle_choice_back(
        &mut self,
        _: &CycleChoiceBack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Companions {
            return;
        }
        self.companion_cycle_choice(true, cx);
    }

    fn swap_companion_form(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section != Section::Companions {
            return;
        }
        let Some(corpus) = self.corpus.clone() else {
            return;
        };
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(spell) = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.spell.clone())
        else {
            self.report(
                format!("{name}'s form is fixed by the feature that grants it"),
                cx,
            );
            cx.notify();
            return;
        };
        let forms: Vec<(String, String)> = corpus
            .companions
            .iter()
            .filter(|d| d.spell.as_deref() == Some(spell.as_str()))
            .filter(|d| {
                blackletter_types::build::companion_available(
                    corpus.as_ref(),
                    &self.doc.character,
                    d,
                )
            })
            .map(|d| (d.index.clone(), d.name.clone()))
            .collect();
        if forms.len() < 2 {
            self.report(
                format!("{name} has no other form open to this character"),
                cx,
            );
            cx.notify();
            return;
        }
        let i = forms.iter().position(|(ix, _)| *ix == index).unwrap_or(0);
        let step = if back { forms.len() - 1 } else { 1 };
        let next = &forms[(i + step) % forms.len()];
        let res = self
            .doc
            .try_edit(move |c| blackletter_types::build::change_familiar_form(&corpus, c, &next.0));
        match res {
            Ok(()) => {
                self.report(
                    format!(
                        "{name} adopts the {label} form — new form, new hit points",
                        label = next.1
                    ),
                    cx,
                );
            }
            Err(e) => self.report(e.to_string(), cx),
        }
        cx.notify();
    }

    /// u / z: spend or restore one charge of the companion's own pool
    /// (the drake's Repair, the free Summon charge).
    fn companion_spend_meter(&mut self, cx: &mut Context<Self>) {
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(mname) = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.meters.meters.keys().min())
            .cloned()
        else {
            self.report(format!("{name} has no charges to use"), cx);
            return;
        };
        let (index_in, mname_in) = (index.clone(), mname.clone());
        let spent = self.doc.try_edit(move |c| {
            let m = c
                .companions
                .get_mut(&index_in)
                .ok_or(())?
                .meters
                .meters
                .get_mut(&mname_in)
                .ok_or(())?;
            if !m.check() {
                return Err(());
            }
            m.spend();
            Ok::<(), ()>(())
        });
        match spent {
            Ok(()) => {
                let m = &self
                    .doc
                    .character
                    .companions
                    .get(&index)
                    .map(|k| &k.meters.meters[&mname]);
                if let Some(m) = m {
                    self.report(
                        format!(
                            "{name}: {mname} {}/{} left",
                            m.slot_number - m.spent,
                            m.slot_number
                        ),
                        cx,
                    );
                }
            }
            Err(()) => self.report(format!("{name} has no {mname} charges left"), cx),
        }
    }

    fn companion_restore_meter(&mut self, cx: &mut Context<Self>) {
        let Some((index, name)) = self.companion_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(mname) = self
            .doc
            .character
            .companions
            .get(&index)
            .and_then(|k| k.meters.meters.keys().min())
            .cloned()
        else {
            self.report(format!("{name} has no charges to restore"), cx);
            return;
        };
        let (index_in, mname_in) = (index.clone(), mname.clone());
        let res = self.doc.try_edit(move |c| {
            let m = c
                .companions
                .get_mut(&index_in)
                .ok_or_else(|| anyhow::anyhow!("no companion {index_in:?}"))?
                .meters
                .meters
                .get_mut(&mname_in)
                .ok_or_else(|| anyhow::anyhow!("no {mname_in} meter"))?;
            if m.spent == 0 {
                anyhow::bail!("no spent {mname_in} charge to restore");
            }
            m.restore();
            Ok(())
        });
        match res {
            Ok(()) => {
                let m = &self
                    .doc
                    .character
                    .companions
                    .get(&index)
                    .map(|k| &k.meters.meters[&mname]);
                if let Some(m) = m {
                    self.report(
                        format!(
                            "{name}: {mname} restored ({}/{} left)",
                            m.slot_number - m.spent,
                            m.slot_number
                        ),
                        cx,
                    );
                }
            }
            Err(e) => self.report(e.to_string(), cx),
        }
    }

    fn features_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let grants = self.grant_rows().len();
        let mut rows: Vec<_> = Vec::new();
        for (i, (name, effects)) in self.grant_rows().into_iter().enumerate() {
            let text = if effects.is_empty() {
                name.clone()
            } else {
                format!("{name} — {effects}")
            };
            // Charge meters render as pips, like the Spells tab slot rows
            // (user ask 2026-11-29); the raw "Meter <name>" summary entry
            // is redundant once the pips show.
            if let Some(mname) = self.charge_meter_name(&name)
                && let Some(m) = self.doc.character.meters.meters.get(&mname)
            {
                let pips: String = "\u{25cf}"
                    .repeat((m.slot_number - m.spent) as usize)
                    .chars()
                    .chain("\u{25cb}".repeat(m.spent as usize).chars())
                    .collect();
                let effects = effects
                    .split("; ")
                    .filter(|s| !s.starts_with("Meter "))
                    .collect::<Vec<_>>()
                    .join("; ");
                let label = if effects.is_empty() {
                    name.clone()
                } else {
                    format!("{name} — {effects}")
                };
                rows.push(self.row_pips(
                    i,
                    label,
                    pips,
                    format!("({} left)", m.slot_number - m.spent),
                    theme::accent(),
                    cx,
                ));
            } else {
                rows.push(self.row(i, text, cx));
            }
            if self.expanded == Some((Section::Features, i)) {
                rows.push(Self::drawer(("feat-desc", i), self.grant_desc(&name)));
            }
        }
        rows.push(self.action_row(grants, "add feat (SRD picker)".into(), cx));
        rows.push(self.action_row(grants + 1, "add feature (SRD picker)".into(), cx));
        rows.push(self.action_row(grants + 2, "add trait (SRD picker)".into(), cx));
        self.section_frame(None, rows, vec![])
    }

    fn grant_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grants = self.grant_rows().len();
        match self.sel {
            s if s == grants => self.open_picker(PickKind::Feat, window, cx),
            s if s == grants + 1 => self.open_picker(PickKind::Feature, window, cx),
            s if s == grants + 2 => self.open_picker(PickKind::Trait, window, cx),
            _ => {
                // Space activates: spend a charge if the grant has one.
                if !self.use_selected_charge(cx) {
                    self.report(
                        "no charges here: enter reads, u spends a charge, D deletes (twice)",
                        cx,
                    );
                }
            }
        }
    }

    fn remove_grant_row(&mut self, cx: &mut Context<Self>) {
        let Some((name, _)) = self.grant_rows().get(self.sel).cloned() else {
            return;
        };
        let removed = self.doc.try_edit(|c| Ok::<_, ()>(c.remove_grant(&name)));
        self.report(
            match removed {
                Ok(true) => format!("{name} removed (ctrl-z to undo)"),
                _ => "nothing to remove".to_string(),
            },
            cx,
        );
    }

    /// Two-keystroke `D` on a spell row: drop the spell from the
    /// spellbook (slot meters are derived, not spells, so they're
    /// refused). Undo restores it.
    fn delete_spell_row(&mut self, cx: &mut Context<Self>) {
        let spells = self.spell_rows();
        let Some((name, _)) = spells.get(self.sel).cloned() else {
            self.report("select a spell row to remove", cx);
            return;
        };
        if self.armed_delete == Some(self.sel) {
            self.armed_delete = None;
            let removed = self
                .doc
                .try_edit(|c| Ok::<_, ()>(c.spells.spells.remove(&name).is_some()));
            self.report(
                match removed {
                    Ok(true) => format!("{name} removed from the spellbook (ctrl-z to undo)"),
                    _ => "nothing to remove".to_string(),
                },
                cx,
            );
            self.sel = self.sel.min(self.rows().saturating_sub(1));
        } else {
            self.armed_delete = Some(self.sel);
            self.report(format!("D again to remove {name}"), cx);
        }
    }

    /// `R` on a spell row: swap a subclass expanded-table spell for a
    /// legal replacement (Clockwork Magic's clause). Offered only when
    /// the spell sits in an expanded table AND `database::grants`
    /// models that subclass's replacement rule — the same refuse-
    /// rather-than-guess contract the build executor keeps.
    fn on_swap_spell(&mut self, _: &SwapSpell, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section != Section::Spells {
            self.report("R replaces a subclass table spell (Spells tab)", cx);
            return;
        }
        let Some((name, _)) = self.spell_rows().get(self.sel).cloned() else {
            return;
        };
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — pickers disabled", cx);
            return;
        };
        // Which subclass's expanded table granted this spell?
        let owner = self
            .doc
            .character
            .classes
            .classes
            .iter()
            .filter(|cl| !cl.subclass.is_empty())
            .find_map(|cl| {
                corpus.subclasses.iter().find(|s| {
                    s.index == cl.subclass
                        && s.spells.iter().any(|e| {
                            name_eq(&e.spell.index, &name) || name_eq(&e.spell.name, &name)
                        })
                })
            });
        let Some(sub) = owner else {
            self.report(
                format!("`{name}` is not a subclass expanded-table spell"),
                cx,
            );
            return;
        };
        let Some(grant) = grant_for(&sub.name) else {
            self.report(
                format!(
                    "{}'s expanded table has no modeled replacement rule",
                    sub.name
                ),
                cx,
            );
            return;
        };
        let from_level = self.doc.character.spells.spells[&name].level;
        let lib = self.library.read(cx).clone();
        let on_sheet: Vec<String> = self.doc.character.spells.spells.keys().cloned().collect();
        let learned = |n: &str| on_sheet.iter().any(|x| name_eq(x, n));
        let mut rows: Vec<(String, String, String)> = Vec::new();
        for sp in &corpus.spells {
            let classes: Vec<String> = sp.classes.iter().map(|c| c.index.clone()).collect();
            if sp.level != from_level
                || !grant.covers_spell(sp.level, &sp.school.index, &classes)
                || learned(&sp.name)
                || learned(&sp.index)
            {
                continue;
            }
            rows.push((
                sp.index.clone(),
                format!("{} — L{}", sp.name, sp.level),
                format!("{} · replaces {name}", sp.school.name),
            ));
        }
        for sp in lib.spells.values() {
            let classes: Vec<String> = sp
                .classes
                .iter()
                .map(|c| format!("{c:?}").to_lowercase())
                .collect();
            let school = format!("{:?}", sp.school);
            if sp.level != from_level
                || !grant.covers_spell(sp.level, &school, &classes)
                || learned(&sp.name)
            {
                continue;
            }
            rows.push((
                Library::custom_index(&sp.name),
                format!("{} — L{} [custom]", sp.name, sp.level),
                format!("{school} · replaces {name}"),
            ));
        }
        if rows.is_empty() {
            self.report(
                format!(
                    "no legal replacement for {name} (level {from_level}, lists {:?}, schools {:?})",
                    grant.lists,
                    grant.schools.unwrap_or(&[])
                ),
                cx,
            );
            return;
        }
        rows.sort_by(|a, b| a.1.cmp(&b.1));
        let from = name.clone();
        let sheet = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Spell,
                rows,
                move |outcome, window, cx| {
                    sheet
                        .update(cx, |v, cx| v.finish_spell_swap(&from, outcome, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.report(
            format!("replace {name}: filter, enter picks, esc cancels"),
            cx,
        );
        cx.notify();
    }

    /// The swap picker's answer: trade the table spell for the chosen
    /// replacement and RECORD it on the sheet, so later retroactive
    /// table grants (level-up) do not resurrect the traded-away spell.
    fn finish_spell_swap(
        &mut self,
        from: &str,
        outcome: PickerOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        window.focus(&self.focus_handle, cx);
        let PickerOutcome::Chosen(index) = outcome else {
            self.report("swap cancelled", cx);
            cx.notify();
            return;
        };
        let Some(corpus) = self.corpus.clone() else {
            cx.notify();
            return;
        };
        let prepared_caster = matches!(
            self.doc.character.casting_mechanic(),
            Some(CastingMechanic::Prepared) | Some(CastingMechanic::PreparedWithSpellbook)
        );
        let replacement = if let Some(custom) = index.strip_prefix("custom:") {
            self.library.read(cx).spells.get(custom).cloned()
        } else {
            corpus
                .spells
                .iter()
                .find(|s| s.index == index)
                .cloned()
                .and_then(|db| {
                    blackletter_types::sheet::spells::Spell::try_from_database(
                        db,
                        &self.doc.character,
                    )
                    .ok()
                })
        };
        let Some(mut sp) = replacement else {
            self.report(format!("replacement `{index}` no longer resolves"), cx);
            cx.notify();
            return;
        };
        sp.prepared = prepared_caster || sp.level == 0;
        let to = if index.starts_with("custom:") {
            sp.name.clone()
        } else {
            index.clone()
        };
        let from_key = from.to_string();
        let label = sp.name.clone();
        self.doc.edit(move |c| {
            c.spells.spells.remove(&from_key.clone());
            c.spells.spells.insert(sp.name.clone(), sp);
            c.expanded_swaps
                .push(blackletter_types::sheet::ExpandedSwap { from: from_key, to });
        });
        self.report(format!("swapped {from} for {label} (ctrl-z to undo)"), cx);
        cx.notify();
    }

    /// enter: expand the selected entry's full description (features,
    /// spells, items), open the SRD picker on add rows, and open the
    /// class-detail popup on the Basic tab.
    fn on_expand_row(&mut self, _: &ExpandRow, window: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse
            && let Some(coin) = self.purse_coin_at(self.sel)
        {
            self.field = Some((FieldTarget::PurseSet, Field::new("")));
            self.report(format!("exact {} count — enter applies", coin.label()), cx);
            cx.notify();
            return;
        }
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        match self.section {
            Section::Basic => self.open_class_info(cx),
            Section::Features => {
                let grants = self.grant_rows().len();
                match self.sel {
                    s if s == grants => self.open_picker(PickKind::Feat, window, cx),
                    s if s == grants + 1 => self.open_picker(PickKind::Feature, window, cx),
                    s if s == grants + 2 => self.open_picker(PickKind::Trait, window, cx),
                    _ => self.toggle_expanded(cx),
                }
            }
            Section::Spells => self.toggle_expanded(cx),
            Section::Inventory if self.sel < self.item_rows().len() => self.toggle_expanded(cx),
            Section::Companions if self.sel < self.companion_rows().len() => {
                self.toggle_expanded(cx);
            }
            Section::Conditions => self.toggle_expanded(cx),
            _ => {}
        }
    }

    fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = match self.expanded {
            Some((s, i)) if s == self.section && i == self.sel => None,
            _ => Some((self.section, self.sel)),
        };
        cx.notify();
    }

    fn open_class_info(&mut self, cx: &mut Context<Self>) {
        let Some(corpus) = self.corpus.clone() else {
            self.report("SRD corpus not found — no class details", cx);
            return;
        };
        let stack = self.doc.character.classes.classes.len();
        let Some(cl) = self
            .doc
            .character
            .classes
            .classes
            .get(self.class_sel)
            .cloned()
        else {
            return;
        };
        self.class_info = Some(cx.new(|_cx| ClassInfoView::new(cl, self.class_sel, stack, corpus)));
        cx.notify();
    }

    fn on_class_next(&mut self, _: &ClassNext, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.class_info.as_ref() {
            v.update(cx, |v, cx| {
                v.move_sel(1);
                v.scroll_handle().scroll_to_item(v.sel());
                cx.notify();
            });
        }
    }

    fn on_class_prev(&mut self, _: &ClassPrev, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.class_info.as_ref() {
            v.update(cx, |v, cx| {
                v.move_sel(-1);
                v.scroll_handle().scroll_to_item(v.sel());
                cx.notify();
            });
        }
    }

    fn on_close_class_info(&mut self, _: &CloseClassInfo, _: &mut Window, cx: &mut Context<Self>) {
        self.class_info = None;
        cx.notify();
    }

    /// Full SRD-ish text for a grant: stored Custom/Desc effects first,
    /// then the corpus entry by name as a fallback.
    fn grant_desc(&self, grant: &str) -> String {
        let c = &self.doc.character;
        let mut parts: Vec<String> = Vec::new();
        for f in &c.features.inner {
            if f.name == grant {
                for e in &f.effects {
                    if let Effect::Custom(d) = e {
                        parts.push(d.clone());
                    }
                }
            }
        }
        for f in c.feats.iter() {
            if f.name == grant && !f.desc.is_empty() {
                parts.push(f.desc.clone());
            }
        }
        for t in c.traits.iter() {
            if t.name == grant && !t.desc.is_empty() {
                parts.push(t.desc.clone());
            }
        }
        if parts.is_empty()
            && let Some(corpus) = &self.corpus
            && let Some(db) = corpus.features.iter().find(|db| db.name == grant)
        {
            parts.push(db.desc.join("\n"));
        }
        if parts.is_empty() {
            return "(no stored description — the SRD entry has none either)".to_string();
        }
        parts.join("\n\n")
    }

    /// The meter carrying a grant's charges, if it has any: the meter
    /// named after the grant itself, else one its effects reference.
    fn charge_meter_name(&self, grant: &str) -> Option<String> {
        let c = &self.doc.character;
        if c.meters.meters.contains_key(grant) {
            return Some(grant.to_string());
        }
        let effects: &[Effect] = c
            .features
            .inner
            .iter()
            .find(|f| f.name == grant)
            .map(|f| &f.effects[..])
            .or_else(|| {
                c.feats
                    .iter()
                    .find(|f| f.name == grant)
                    .and_then(|f| f.feature.as_ref())
                    .map(|f| &f.effects[..])
            })
            .or_else(|| {
                c.traits
                    .iter()
                    .find(|t| t.name == grant)
                    .and_then(|t| t.feature.as_ref())
                    .map(|t| &t.effects[..])
            })
            .unwrap_or(&[][..]);
        effects.iter().find_map(|e| match e {
            Effect::Meter(m) if c.meters.meters.contains_key(&m.name) => Some(m.name.clone()),
            _ => None,
        })
    }

    /// `u`: spend one charge of the selected grant's meter.
    fn on_use_charge(&mut self, _: &UseCharge, _: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section == Section::Companions {
            self.companion_spend_meter(cx);
            cx.notify();
            return;
        }
        if self.section != Section::Features {
            return;
        }
        self.use_selected_charge(cx);
        cx.notify();
    }

    /// Spend one charge of the selected grant's meter; false when the
    /// grant has no charges at all.
    fn use_selected_charge(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((name, _)) = self.grant_rows().get(self.sel).cloned() else {
            return false;
        };
        let Some(mname) = self.charge_meter_name(&name) else {
            self.report(format!("{name} has no charges to use"), cx);
            return false;
        };
        let spent = self.doc.try_edit(|c| {
            let m = c.meters.meters.get_mut(&mname).ok_or(())?;
            if !m.check() {
                return Err(());
            }
            m.spend();
            Ok::<(), ()>(())
        });
        match spent {
            Ok(()) => {
                self.last_spent_charge = Some(mname.clone());
                let m = &self.doc.character.meters.meters[&mname];
                self.report(
                    format!(
                        "{name}: {}/{} charges left",
                        m.slot_number - m.spent,
                        m.slot_number
                    ),
                    cx,
                );
            }
            Err(()) => {
                self.report(
                    format!("{name}: no charges left — a rest restores them"),
                    cx,
                );
            }
        }
        true
    }

    /// `D`: delete a grant or a known spell, but only after the same key
    /// re-arms on the same row (user ruling 2026-11-24: removal must be
    /// hard to fat-finger; spell removal added 2026-11-29).
    fn on_delete_grant(&mut self, _: &DeleteGrant, _: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section == Section::Spells {
            self.delete_spell_row(cx);
            cx.notify();
            return;
        }
        if self.section == Section::Purse {
            self.delete_gem(cx);
            cx.notify();
            return;
        }
        if self.section != Section::Features {
            self.report(
                "D removes entries on the Spells, Purse, and Features tabs",
                cx,
            );
            return;
        }
        let grants = self.grant_rows().len();
        if self.sel >= grants {
            return;
        }
        if self.armed_delete == Some(self.sel) {
            self.armed_delete = None;
            self.remove_grant_row(cx);
        } else {
            let Some((name, _)) = self.grant_rows().get(self.sel).cloned() else {
                return;
            };
            self.armed_delete = Some(self.sel);
            self.report(format!("D again to delete {name}"), cx);
        }
        cx.notify();
    }

    /// `M`: drop a class from a multiclass. The FIRST class is never
    /// removable (it's the original class everything keys off — D&D
    /// multiclassing has no "delete your starting class" rule), and
    /// only ever the SELECTED class, never a neighbor.
    fn on_remove_class(&mut self, _: &RemoveClass, _: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || self.levelup.is_some()
            || self.form.is_some()
            || self.class_info.is_some()
            || self.asi.is_some()
        {
            return;
        }
        if self.section == Section::Companions {
            self.companion_count(-1, cx);
            cx.notify();
            return;
        }
        if self.section != Section::Basic {
            return;
        }
        let n = self.doc.character.classes.classes.len();
        if n < 2 {
            self.report("can't remove the only class", cx);
            return;
        }
        let i = self.class_sel.min(n - 1);
        if i == 0 {
            self.report(
                "can't remove the first class — select a later class to remove it",
                cx,
            );
            return;
        }
        let removed = self.doc.try_edit(|c| {
            let cl = c.classes.classes.remove(i);
            // Ledger integrity: entries for the removed class drop and
            // every higher slot shifts down.
            c.shift_class_pos_after_removal(i);
            Ok::<_, ()>(cl)
        });
        match removed {
            Ok(cl) => {
                self.doc.character.sync_spell_slots();
                self.class_sel = self
                    .class_sel
                    .min(self.doc.character.classes.classes.len() - 1);
                self.report(
                    format!(
                        "{} removed — hit points kept as-is (ctrl-z to undo)",
                        cl.class
                    ),
                    cx,
                );
            }
            Err(()) => self.report("could not remove that class", cx),
        }
        cx.notify();
    }

    fn notes_section(&self, _cx: &mut Context<Self>) -> AnyElement {
        let lore = &self.doc.character.lore;
        let blocks = [
            ("Backstory", &lore.backstory),
            ("Personality", &lore.personality_traits),
            ("Physical", &lore.physical_traits),
            ("Allies", &lore.allies),
            ("Enemies", &lore.enemies),
        ];
        let mut out = Vec::new();
        for (label, text) in blocks {
            if text.trim().is_empty() {
                continue;
            }
            out.push(
                div()
                    .mb_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::faint())
                            .child(label.to_uppercase()),
                    )
                    .children(text.lines().map(|l| {
                        div()
                            .text_sm()
                            .text_ellipsis()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(l.to_string())
                    })),
            );
        }
        if out.is_empty() {
            out.push(
                div()
                    .text_sm()
                    .text_color(theme::dim())
                    .child("no lore recorded"),
            );
        }
        self.scrollable(div())
            .flex()
            .flex_col()
            .p_2()
            .child(
                div()
                    .text_sm()
                    .text_color(theme::dim())
                    .child("lore (read-only here — edit via the vault or a future editor)"),
            )
            .children(out)
            .into_any_element()
    }

    /// Bottom bar: hotkey legend on the left ~3/4, a fixed-height
    /// auto-scrolling roll log on the right ~1/4 (plan ask 2026-11-24).
    /// The log is a plain div — no focus handle, so a stray click can
    /// never park the keyboard somewhere it can't get back from.
    fn tray(&self, cx: &mut Context<Self>) -> AnyElement {
        let _ = cx;
        // The legend is CONTEXT-DEPENDENT (user ruling 2026-11-29): two
        // global lines for keys that work everywhere, plus one line of
        // keys that actually do something on the visible section.
        let section_line: &str = match self.section {
            Section::Basic => {
                "j/k select class  + level up (opens the level-up screen)  - level down\n\
                 m add class  M remove class  enter class details  e rename  / race picker"
            }
            Section::Abilities => "j/k select  +/- adjust score",
            Section::Skills => "j/k select  space toggles proficiency",
            Section::Combat => {
                "space activates row  +/- adjusts row value  d damage  t cycle type\n\
                 r roll death save  s/S rest  (death-save rows set saves manually)"
            }
            Section::Spells => {
                "space prepared  t cast  z restore slot  enter read  D remove spell (twice)\n\
                 / add spell (SRD)  n custom spell  w look up in wiki"
            }
            Section::Inventory => {
                "space equip/add  +/- quantity (to 0 removes)  enter read\n\
                 / add item (SRD)  n custom item  w look up in wiki"
            }
            Section::Purse => {
                "a add coins  x spend (smart change)  c consolidate  s sell gem\n\
                 space break one coin down  +/- nudge  enter set exact  n add gem  D delete gem (twice)"
            }
            Section::Companions => {
                "space summon/dismiss or cast  +/- wound or heal  m/M horde +1/-1\n\
                 t/T cycle spirit type or essence  g/G change form  u/z meter charge  enter read  w wiki"
            }
            Section::Features => {
                "space/u use charge  z restore charge  enter read  D delete (twice)\n\
                 / add from SRD  n custom entry  w look up in wiki"
            }
            Section::Conditions => {
                "space add/remove  +/- duration  t tick durations  enter read description  w look up in wiki"
            }
            Section::Notes => "lore is read-only here",
        };
        let lines: Vec<_> = self
            .roll_log
            .iter()
            .map(|l| {
                div()
                    .text_xs()
                    .text_color(theme::subtext())
                    .child(l.clone())
            })
            .collect();
        div()
            .border_t_1()
            .border_color(theme::border())
            .px_2()
            .py_1()
            .flex()
            .flex_row()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::dim())
                            .child("a attack   v save   c check   x roll damage   d apply damage   f heal   z restore slot/charge/die   r death save   s/S rest"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::dim())
                            .child("[ ] section   ctrl-z undo   ctrl-s save   ctrl-,/. character   ctrl-p pick character"),
                    )
                    .child(div().text_xs().text_color(theme::muted()).child(section_line)),
            )
            .child(
                div()
                    .w_1_4()
                    .h_20()
                    .id("roll-log")
                    .overflow_y_scroll()
                    .track_scroll(&self.log_scroll)
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(lines),
            )
            .into_any_element()
    }

    fn combat_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let rows: Vec<_> = COMBAT_LABELS
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let detail = match i {
                    0 => format!("  [type: {:?}]", self.damage_type),
                    2 => format!("  (temp {})", c.health.bonus),
                    3 => match c.armor_class.flat {
                        Some(v) => format!("  (pinned at {v})"),
                        None => "  (derived)".to_string(),
                    },
                    4 => format!("  (gp {})", c.purse.gp),
                    5 => format!("  (level {})", c.exhaustion),
                    8 => {
                        let rem: i64 = c
                            .classes
                            .classes
                            .iter()
                            .map(|k| k.healing_die_remaining)
                            .sum();
                        let tot: i64 = c.classes.classes.iter().map(|k| k.max_healing_die).sum();
                        let die = c
                            .classes
                            .classes
                            .first()
                            .map_or(String::new(), |k| format!(" d{}", k.hit_dice.max()));
                        format!("  ({rem}/{tot}{die})")
                    }
                    9 => format!(
                        "  ({}S/{}F{})",
                        c.death_saves.successes,
                        c.death_saves.failures,
                        if c.death_saves.stable { ", stable" } else { "" }
                    ),
                    11 => format!("  ({} now)", c.death_saves.successes),
                    12 => format!("  ({} now)", c.death_saves.failures),
                    13 => format!(
                        "  ({})",
                        if c.death_saves.stable {
                            "stable"
                        } else {
                            "unstable"
                        }
                    ),
                    _ => String::new(),
                };
                self.row(i, format!("{label}{detail}"), cx)
            })
            .collect();
        let ds = &c.death_saves;
        self.section_frame(
            Some(
                div()
                    .text_sm()
                    .child(format!(
                        "HP {} / {}   death saves: {}S / {}F{}",
                        c.health.current,
                        c.max_health_total(),
                        ds.successes,
                        ds.failures,
                        if ds.stable { "  STABLE" } else { "" }
                    ))
                    .into_any_element(),
            ),
            rows,
            vec![],
        )
    }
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

impl Render for SheetView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field_active = self.field.is_some();
        let picker_open = self.picker.is_some();
        let form_open = self.form.is_some();
        div()
            .track_focus(&self.focus_handle)
            // While the picker is open its context replaces SHEET_CTX at the
            // root too: printable keys bound in SHEET_CTX (`a`, `d`, `r`)
            // would otherwise steal keystrokes from the picker's field.
            .key_context(if picker_open {
                crate::picker::PICKER_CTX
            } else if self.levelup.is_some() {
                crate::levelup_view::LEVELUP_CTX
            } else if form_open {
                crate::form::FORM_CTX
            } else if self.class_info.is_some() {
                CLASS_CTX
            } else if self.asi.is_some() {
                ASI_CTX
            } else if field_active {
                crate::dungeon_view::FIELD_CTX
            } else {
                SHEET_CTX
            })
            .size_full()
            .flex()
            .gap_2()
            .p_2()
            .on_action(cx.listener(Self::on_wiki_lookup))
            .on_action(cx.listener(Self::on_next_section))
            .on_action(cx.listener(Self::on_prev_section))
            .on_action(cx.listener(Self::on_select_class_up))
            .on_action(cx.listener(Self::on_select_class_down))
            .on_action(cx.listener(Self::on_level_up))
            .on_action(cx.listener(Self::on_level_down))
            .on_action(cx.listener(Self::on_add_class))
            .on_action(cx.listener(Self::on_edit_name))
            .on_action(cx.listener(Self::on_field_submit))
            .on_action(cx.listener(Self::on_field_cancel))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_toggle_row))
            .on_action(cx.listener(Self::on_quick_damage))
            .on_action(cx.listener(Self::on_quick_heal))
            .on_action(cx.listener(Self::on_restore_slot))
            .on_action(cx.listener(Self::on_cycle_damage_type))
            .on_action(cx.listener(Self::on_roll_death_save))
            .on_action(cx.listener(Self::on_short_rest))
            .on_action(cx.listener(Self::on_long_rest))
            .on_action(cx.listener(Self::on_tray_attack))
            .on_action(cx.listener(Self::on_tray_save))
            .on_action(cx.listener(Self::on_tray_check))
            .on_action(cx.listener(Self::on_tray_damage))
            .on_action(cx.listener(Self::on_open_picker))
            .on_action(cx.listener(Self::on_new_custom))
            .on_action(cx.listener(Self::on_expand_row))
            .on_action(cx.listener(Self::on_use_charge))
            .on_action(cx.listener(Self::on_delete_grant))
            .on_action(cx.listener(Self::on_swap_spell))
            .on_action(cx.listener(Self::on_swap_companion_form))
            .on_action(cx.listener(Self::on_swap_companion_form_back))
            .on_action(cx.listener(Self::on_cycle_choice_back))
            .on_action(cx.listener(Self::on_remove_class))
            .on_action(cx.listener(Self::on_class_next))
            .on_action(cx.listener(Self::on_class_prev))
            .on_action(cx.listener(Self::on_close_class_info))
            .child(self.nav(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // Stretch to the root's height: gpui flex defaults to
                    // start-alignment on the cross axis, so without this the
                    // column grows to its content and the section's
                    // overflow_y_scroll viewport never engages.
                    .h_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .when_some(self.field.as_ref(), |d, _| {
                        d.child(
                            div()
                                .mb_1()
                                .w(gpui::px(320.))
                                .child(FieldElement::new(cx.entity())),
                        )
                    })
                    .child(self.center(cx))
                    .child(self.tray(cx)),
            )
            .child(self.summary())
            .when(field_active, |this| {
                let this = crate::field_key_actions!(this, cx, after_sheet_field_change);
                this.on_action(
                    cx.listener(|this, _: &crate::field::FieldBackspace, _, cx| {
                        if let Some((_, f)) = this.field.as_mut() {
                            f.backspace();
                            cx.notify();
                        }
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::field::FieldDelete, _, cx| {
                    if let Some((_, f)) = this.field.as_mut() {
                        f.delete_forward();
                        cx.notify();
                    }
                }))
                .on_action(
                    cx.listener(|this, _: &crate::field::FieldDeleteWordBack, _, cx| {
                        if let Some((_, f)) = this.field.as_mut() {
                            f.delete_word_back();
                            cx.notify();
                        }
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::field::FieldLeft, _, cx| {
                    if let Some((_, f)) = this.field.as_mut() {
                        f.step_caret(-1);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(
                    |this, _: &crate::field::FieldRight, _, cx| {
                        if let Some((_, f)) = this.field.as_mut() {
                            f.step_caret(1);
                            cx.notify();
                        }
                    },
                ))
            })
            // The SRD picker paints last over a dim scrim, centered: the
            // scrim says "modal", the centering says what it belongs to.
            .when_some(self.picker.clone(), |d, p| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(p),
                )
            })
            // The level-up overlay rides the same scrim treatment.
            .when_some(self.levelup.clone(), |d, l| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(l),
                )
            })
            // The class-detail popup rides the same scrim treatment.
            .when_some(self.class_info.clone(), |d, v| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(v),
                )
            })
            // ...and so does the ASI menu.
            .when_some(self.asi.clone(), |d, v| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(v),
                )
            })
            // The custom-entry form rides the same scrim treatment.
            .when_some(self.form.clone(), |d, f| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme::scrim())
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(gpui::px(56.))
                        .child(f),
                )
            })
    }
}

/// Added/removed entries of one list field, debug-formatted.
fn diff_list<T: PartialEq + std::fmt::Debug>(
    out: &mut Vec<String>,
    label: &str,
    before: &[T],
    after: &[T],
) {
    for x in after.iter().filter(|x| !before.contains(x)) {
        out.push(format!("+{label} {x:?}"));
    }
    for x in before.iter().filter(|x| !after.contains(x)) {
        out.push(format!("-{label} {x:?}"));
    }
}

/// One Abilities row: the EFFECTIVE score beside the effective modifier,
/// with provenance tags. The row used to print `base` beside the
/// effective modifier, so a Human's +1 (a `modifiers()` bonus, never in
/// base) read as "19 (+5)" — score and bonus disagreed on screen
/// (2026-12-04, Aldric's sheet). `[ASI +n]` marks level-up bumps baked
/// into base; `[+m bonus]` marks the modifiers() layer (racial, item,
/// feature) that base does not show.
fn ability_row_text(c: &blackletter_types::Character, score: Score) -> String {
    let from_asi: i64 = c
        .level_grants
        .iter()
        .flat_map(|g| g.deltas.iter())
        .filter(|(s, _)| *s == score)
        .map(|(_, n)| *n)
        .sum();
    let bonus = c.modifiers().score_bonus(score);
    let effective = c.ability_scores.get(&score).get() + bonus;
    let mut tag = String::new();
    if from_asi > 0 {
        tag.push_str(&format!("  [ASI +{from_asi}]"));
    }
    if bonus != 0 {
        tag.push_str(&format!("  [{bonus:+} bonus]"));
    }
    format!(
        "{:<14} {:>3}  ({:+}){tag}",
        format!("{score}"),
        effective,
        c.ability_modifier_for(score),
    )
}

/// Human-readable diff of two modifier aggregates: only what changed.
/// Text-first lines; `{:?}` on the list entries is deliberate (Score and
/// Skill debug forms read fine).
fn diff_modifiers(before: &Modifiers, after: &Modifiers) -> Vec<String> {
    let mut out = Vec::new();
    for (label, b, a) in [
        ("AC", before.ac, after.ac),
        ("initiative", before.initiative, after.initiative),
        ("speed", before.speed, after.speed),
        (
            "HP per level",
            before.health_bonus_per_level,
            after.health_bonus_per_level,
        ),
        (
            "exhaustion",
            i64::from(before.exhaustion_level),
            i64::from(after.exhaustion_level),
        ),
    ] {
        if a != b {
            out.push(format!("{label} {:+}", a - b));
        }
    }
    diff_list(
        &mut out,
        "score bonus",
        &before.score_bonuses,
        &after.score_bonuses,
    );
    diff_list(
        &mut out,
        "skill bonus",
        &before.skill_bonuses,
        &after.skill_bonuses,
    );
    diff_list(
        &mut out,
        "save bonus",
        &before.save_bonuses,
        &after.save_bonuses,
    );
    diff_list(
        &mut out,
        "proficiency",
        &before.proficiencies,
        &after.proficiencies,
    );
    diff_list(&mut out, "expertise", &before.expertise, &after.expertise);
    diff_list(&mut out, "sense", &before.senses, &after.senses);
    diff_list(&mut out, "meter", &before.meters, &after.meters);
    diff_list(&mut out, "granted spell", &before.spells, &after.spells);
    diff_list(
        &mut out,
        "condition immunity",
        &before.condition_immunities,
        &after.condition_immunities,
    );
    diff_list(
        &mut out,
        "resistance",
        &before.resistances,
        &after.resistances,
    );
    diff_list(&mut out, "immunity", &before.immunities, &after.immunities);
    diff_list(
        &mut out,
        "vulnerability",
        &before.vulnerabilities,
        &after.vulnerabilities,
    );
    diff_list(
        &mut out,
        "armor base",
        &before.armor_bases,
        &after.armor_bases,
    );
    diff_list(
        &mut out,
        "ability adds to AC",
        &before.ability_ac_bonuses,
        &after.ability_ac_bonuses,
    );
    for (label, b, a) in [
        (
            "check disadvantage",
            before.check_disadvantage,
            after.check_disadvantage,
        ),
        (
            "attack disadvantage",
            before.attack_disadvantage,
            after.attack_disadvantage,
        ),
        (
            "attacks against you: advantage",
            before.attacks_against_advantage,
            after.attacks_against_advantage,
        ),
        (
            "attacks against you: disadvantage",
            before.attacks_against_disadvantage,
            after.attacks_against_disadvantage,
        ),
        (
            "can't take actions",
            before.cant_take_actions,
            after.cant_take_actions,
        ),
        ("speed zero", before.speed_zero, after.speed_zero),
        (
            "melee auto-critical",
            before.melee_auto_critical,
            after.melee_auto_critical,
        ),
        (
            "own attacks: advantage",
            before.own_attack_advantage,
            after.own_attack_advantage,
        ),
        ("speed halved", before.speed_halved, after.speed_halved),
        (
            "all saves disadvantaged",
            before.all_saves_disadvantaged,
            after.all_saves_disadvantaged,
        ),
        ("max HP halved", before.max_hp_halved, after.max_hp_halved),
        (
            "nonmagical weapon resistance",
            before.nonmagical_weapon_resistance,
            after.nonmagical_weapon_resistance,
        ),
        (
            "all damage resistant",
            before.all_damage_resistant,
            after.all_damage_resistant,
        ),
    ] {
        if a != b {
            out.push(format!("{}{label}", if a { "+" } else { "-" }));
        }
    }
    out
}

/// `$after` hook for `field_key_actions!`: cut/paste change the text, but
/// sheet fields only commit on submit, so there is nothing to recompute.
pub fn after_sheet_field_change(_v: &mut SheetView, _cx: &mut Context<SheetView>) {}

/// The rows each custom-entry kind asks for, with defaults. Kept flat and
/// text-first: parsing is forgiving (bad numbers fall back, unknown schools
/// default), because the form is a quick capture tool, not a rules validator.
fn form_specs(kind: PickKind) -> Vec<(&'static str, String)> {
    let spec = |pairs: &[(&'static str, &str)]| {
        pairs.iter().map(|(l, v)| (*l, (*v).to_string())).collect()
    };
    match kind {
        PickKind::Spell => spec(&[
            ("name", ""),
            ("level", "1"),
            ("school", "Evocation"),
            ("cast time", "1 action"),
            ("range", "30 ft."),
            ("duration", "Instantaneous"),
            ("description", ""),
        ]),
        PickKind::Item => spec(&[("name", ""), ("quantity", "1"), ("description", "")]),
        PickKind::Feat => spec(&[("name", ""), ("description", "")]),
        PickKind::Feature => spec(&[("name", ""), ("description", "")]),
        PickKind::Trait => spec(&[("name", ""), ("description", "")]),
        PickKind::Race
        | PickKind::Class
        | PickKind::Background
        | PickKind::Subrace
        | PickKind::Character
        | PickKind::Ability
        | PickKind::Subclass => Vec::new(),
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autosave::Autosave;
    use crate::root::Mode;
    use crate::session::Session;
    use gpui::{Entity, TestAppContext, WindowHandle};

    fn open_sheet(cx: &mut TestAppContext) -> (WindowHandle<RootView>, Entity<RootView>) {
        open_sheet_with(cx, None)
    }

    fn test_corpus() -> Arc<Corpus> {
        Arc::new(test_corpus_owned())
    }

    fn test_corpus_owned() -> Corpus {
        use blackletter_types::database::reference::Edition;
        // The corpus is vendored in-repo under `srd/`.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads")
    }

    fn open_sheet_with(
        cx: &mut TestAppContext,
        corpus: Option<Arc<Corpus>>,
    ) -> (WindowHandle<RootView>, Entity<RootView>) {
        open_sheet_sized(cx, corpus, None)
    }

    /// `window_size: Some(..)` opens a fixed-size window (layout-sensitive
    /// tests: the default maximized test window never overflows).
    fn open_sheet_sized(
        cx: &mut TestAppContext,
        corpus: Option<Arc<Corpus>>,
        window_size: Option<gpui::Size<gpui::Pixels>>,
    ) -> (WindowHandle<RootView>, Entity<RootView>) {
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            cx.bind_keys(crate::levelup_view::levelup_keys());
            cx.bind_keys(crate::class_view::class_keys());
            cx.bind_keys(crate::asi_view::asi_keys());
            Autosave::init(cx);
        });
        let window = match window_size {
            Some(size) => cx.open_window(size, |_, cx| {
                RootView::new(
                    cx,
                    Session::default(),
                    None,
                    corpus.clone(),
                    Library::default(),
                    None,
                    None,
                )
            }),
            None => cx.add_window(|_, cx| {
                RootView::new(
                    cx,
                    Session::default(),
                    None,
                    corpus,
                    Library::default(),
                    None,
                    None,
                )
            }),
        };
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        // Sheet mode is the default mode; build the view explicitly.
        let root = window.root(cx).unwrap();
        let _ = window.update(cx, |view, window, cx| view.ensure_sheet(window, cx));
        (window, root)
    }

    fn sheet(cx: &TestAppContext, root: &Entity<RootView>) -> Entity<SheetView> {
        cx.read(|cx| root.read(cx).sheet_view().cloned())
            .expect("sheet view built")
    }

    #[gpui::test]
    #[ignore]
    fn bench_sheet_frames(cx: &mut TestAppContext) {
        use std::time::Instant;
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        cx.run_until_parked();
        let t = Instant::now();
        for _ in 0..50 {
            let _ = window.update(cx, |v, window, cx| {
                let _ = v.render(window, cx);
            });
        }
        eprintln!("sheet root render x50 (element build): {:?}", t.elapsed());
        let t = Instant::now();
        for _ in 0..10 {
            root.update(cx, |_v, cx| cx.notify());
            cx.run_until_parked();
        }
        eprintln!("sheet full frame idle x10: {:?}", t.elapsed());
        let t = Instant::now();
        for _ in 0..10 {
            cx.simulate_keystrokes(window.into(), "j");
            cx.run_until_parked();
        }
        eprintln!("sheet full frame keystroke x10: {:?}", t.elapsed());
        // The wiki detail WITH a character loaded: the add-preview delta
        // (clone-and-diff) rides every wiki typing frame in real use.
        let wiki = window
            .update(cx, |_view, _window, cx| {
                let weak = cx.entity().downgrade();
                cx.new(|app| {
                    crate::wiki_view::WikiView::new(
                        test_corpus(),
                        app.new(|_| blackletter_types::library::Library::default()),
                        Some(weak),
                        None,
                        None,
                        app,
                    )
                })
            })
            .unwrap();
        wiki.update(cx, |w, cx| {
            let t = Instant::now();
            for _ in 0..200 {
                let d = w.selected_detail(cx);
                std::hint::black_box(d.as_ref().map(|d| d.delta.len()));
            }
            eprintln!("selected_detail x200 (with char): {:?}", t.elapsed());
        });
    }

    #[gpui::test]
    fn level_keys_change_levels_and_derived_numbers(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        let pb0 = cx.read(|cx| view.read(cx).doc().character.skills.proficiency_bonus);
        cx.simulate_keystrokes(window.into(), "= = = =");
        cx.run_until_parked();
        let (level, pb) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.classes.total_level(), c.skills.proficiency_bonus)
        });
        assert_eq!(level, 5);
        assert_eq!((pb0, pb), (2, 3), "PB derives from total level");
        // Undo walks the snapshots back one keystroke at a time.
        cx.simulate_keystrokes(window.into(), "ctrl-z ctrl-z ctrl-z ctrl-z");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.classes.total_level()),
            1
        );
    }

    #[gpui::test]
    fn level_up_overlay_walks_a_fighter_from_1_to_2(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "=");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).levelup.is_some()),
            "the overlay opens on + in Basic"
        );
        // HP step: enter accepts the fixed gain; confirm: enter applies.
        cx.simulate_keystrokes(window.into(), "enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.levelup.is_none(), "overlay closed after confirm");
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 2);
            // CON 10 (mod 0): fixed gain is d10/2 + 1 + 0 = 6.
            assert_eq!(c.health.max, hp0 + 6);
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Action Surge")),
                "level-2 grant landed"
            );
        });
        // One ctrl-z walks the whole level-up back (single undo snapshot).
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 1, "undo reverts the level");
            assert_eq!(c.health.max, hp0, "undo reverts the HP");
        });
    }

    #[gpui::test]
    fn level_up_overlay_esc_cancels_without_touching_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "= r escape");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.levelup.is_none(), "esc closes the overlay");
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 1, "level untouched");
            assert_eq!(c.health.max, hp0, "HP untouched");
        });
        // Keyboard focus came back to the sheet: `]` moves sections.
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).section),
            Section::Abilities,
            "focus is back on the sheet after cancel"
        );
    }

    #[gpui::test]
    fn level_up_overlay_prompts_subclass_at_3_and_asi_at_4(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // L1 -> L2 (HP, confirm).
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        // L2 -> L3: HP enter, subclass step accepts the first option
        // (champion, per the corpus order the engine tests rely on),
        // confirm enter.
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert_eq!(c.classes[0].subclass, "champion", "subclass applied");
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Improved Critical")),
                "champion level-3 feature granted"
            );
        });
        // L3 -> L4: HP enter, confirm enter — the ASI level chains the
        // feat picker (ASI row first) and the sheet stays untouched
        // until the feat-or-ASI decision lands.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.doc.character.classes[0].get_level(),
                3,
                "the level is held until the ASI/feat decision"
            );
            assert_eq!(
                v.picker.as_ref().unwrap().read(cx).row_indexes()[0],
                "asi",
                "the chained picker leads with the ASI row"
            );
        });
        // Pick the ASI row: the ASI menu opens; `l` bumps STR twice.
        cx.simulate_keystrokes(window.into(), "enter l l enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 4);
            assert_eq!(c.ability_scores.str.base, 12, "STR +2 from the ASI");
        });
    }

    #[gpui::test]
    fn level_down_past_the_archetype_unpicks_the_subclass(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).doc().character.classes[0].subclass,
                "champion",
                "archetype picked at 3"
            );
        });
        // `-` peels L3: the ledger revokes the champion grants, and the
        // archetype pick must be cleared with them (the bug: a stale
        // subclass string suppressed the overlay's archetype step
        // forever after a level-down).
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 2);
            assert_eq!(c.classes[0].subclass, "", "the archetype pick revoked");
        });
        // L2 -> L3 again: the overlay prompts the archetype once more.
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert_eq!(
                c.classes[0].subclass, "champion",
                "the archetype step re-appeared"
            );
        });
    }

    #[gpui::test]
    fn level_up_feat_pick_applies_level_and_feat_in_one_snapshot(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        // L4: the feat picker chains open; pick the first feat row
        // (row 1, under the ASI row) — picker movement is arrows,
        // printables go to the filter field.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "down enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 4, "level applied with the feat");
            assert_eq!(
                c.ability_scores.str.base, 10,
                "no ASI bumps with feat chosen"
            );
            assert_eq!(c.feats.len(), 1, "the picked feat landed");
        });
        // One ctrl-z walks level + feat back together.
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(v.doc().character.classes[0].get_level(), 3);
            assert!(v.doc().character.feats.is_empty(), "undo took the feat too");
            assert!(v.doc().character.health.max < hp0, "undo took the HP too");
        });
    }

    #[gpui::test]
    fn asi_menu_offers_two_points_capped_per_stat_and_applies(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Walk to L4: the ASI level chains the feat picker open with
        // the ASI row, so the points are never silently lost.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.doc.character.classes[0].get_level(),
                3,
                "held for the decision"
            );
            assert_eq!(
                v.picker.as_ref().unwrap().read(cx).row_indexes()[0],
                "asi",
                "the ASI level offers the ASI row through the picker"
            );
        });
        // Pick the ASI row: the standalone menu opens.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).asi.is_some()));
        // Three bumps on STR: the third is refused (max +2 per stat).
        cx.simulate_keystrokes(window.into(), "l l l");
        cx.run_until_parked();
        cx.read(|cx| {
            let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
            assert_eq!(asi.deltas(), vec![(Score::Str, 2)], "PHB +2 cap");
        });
        // Splitting past the budget is refused too.
        cx.simulate_keystrokes(window.into(), "j l");
        cx.run_until_parked();
        cx.read(|cx| {
            let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
            assert_eq!(asi.deltas(), vec![(Score::Str, 2)], "budget of 2 total");
        });
        // `h` takes a bump back off the selected score (walk `k` back
        // to STR first — `j` had moved selection to DEX).
        cx.simulate_keystrokes(window.into(), "k h");
        cx.run_until_parked();
        cx.read(|cx| {
            let asi = view.read(cx).asi.as_ref().unwrap().read(cx);
            assert_eq!(asi.deltas(), vec![(Score::Str, 1)], "h decreases");
        });
        // Reset, split 1/1, apply.
        cx.simulate_keystrokes(window.into(), "r l j l enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.asi.is_none(), "the menu closed on confirm");
            let c = &v.doc.character;
            assert_eq!(
                c.classes[0].get_level(),
                4,
                "the level applied with the ASI"
            );
            assert_eq!(c.ability_scores.str.base, 11);
            assert_eq!(c.ability_scores.dex.base, 11);
        });
    }

    #[gpui::test]
    fn cancelling_the_chained_asi_menu_cancels_the_whole_level_up(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        // L3 -> L4: the feat picker chains; pick the ASI row.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).asi.is_some()));
        // Esc in the ASI menu cancels the ENTIRE level-up: an
        // incomplete character improvement must not land on the sheet.
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.asi.is_none(), "esc closes the ASI menu");
            assert!(
                v.pending_levelup.is_none(),
                "the pending level-up was dropped"
            );
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 3, "the level was NOT applied");
            assert_eq!(c.health.max, hp0, "HP untouched");
            assert_eq!(c.ability_scores.str.base, 10, "no bumps");
        });
    }

    #[gpui::test]
    fn level_down_revokes_asi_bumps_from_the_ledger(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Walk to L4 taking the ASI: +2 STR via the chained menu.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter l l enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.ability_scores.str.base, 12);
            assert_eq!(c.level_grants.len(), 3, "one entry per level entered");
        });
        // `-` down from 4: the ledger revokes exactly the L4 bumps.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert_eq!(c.ability_scores.str.base, 10, "ASI bumps revoked");
            assert!(c.level_grants.len() == 2, "only the L4 entry was consumed");
        });
        // `-` again (L3, no ASI level): nothing else changes.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 2);
            assert_eq!(c.ability_scores.str.base, 10);
        });
    }

    #[gpui::test]
    fn level_down_revokes_an_asi_swap_feat(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Walk to L4 taking a FEAT instead of the bumps.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "down enter");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).doc().character.feats.len()), 1);
        // `-` down from 4: the ledger's feat is revoked with the level.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 3);
            assert!(c.feats.is_empty(), "the ASI-swap feat was revoked");
            assert!(c.level_grants.iter().all(|g| g.level != 4));
        });
    }

    #[gpui::test]
    fn level_down_revokes_hp_and_granted_features(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        // L1 -> L2: Action Surge (with its charge meter) + fixed HP.
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 2);
            assert!(c.health.max > hp0);
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Action Surge"))
            );
        });
        // `-`: HP and the level-2 feature come back off.
        cx.simulate_keystrokes(window.into(), "-");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes[0].get_level(), 1);
            assert_eq!(c.health.max, hp0, "the level's HP was revoked");
            assert!(
                !c.features
                    .inner
                    .iter()
                    .any(|f| f.name.contains("Action Surge")),
                "the granted feature was revoked"
            );
            assert!(!c.meters.meters.contains_key("Action Surge (1 use)"));
        });
    }

    #[gpui::test]
    fn the_first_class_can_never_be_removed(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Give the sheet a multiclass directly (wizard second, with one
        // ledgered level of its own).
        view.update(cx, |v, _| {
            let mut w = v.doc.character.classes.classes[0].clone();
            w.set_class("wizard");
            w.set_level(1);
            w.subclass = String::new();
            v.doc.character.classes.classes.push(w);
            v.doc
                .character
                .level_grants
                .push(blackletter_types::sheet::LevelGrant {
                    class_pos: 1,
                    class_index: "wizard".into(),
                    level: 1,
                    hp: 6,
                    feature_names: vec!["Spellcasting: Wizard".into()],
                    subclass_feature_names: Vec::new(),
                    deltas: Vec::new(),
                    feat: None,
                    superseded_features: Vec::new(),
                });
        });
        // `M` with the FIRST class selected: refused, stack intact.
        view.update(cx, |v, _| v.class_sel = 0);
        cx.simulate_keystrokes(window.into(), "M");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(
                v.doc().character.classes.classes.len(),
                2,
                "first class kept"
            );
            assert_eq!(v.doc().character.level_grants.len(), 1, "ledger untouched");
        });
        // `M` with the SECOND class selected: removed, and its ledger
        // entries drop with it.
        view.update(cx, |v, _| v.class_sel = 1);
        cx.simulate_keystrokes(window.into(), "M");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            let c = &v.doc().character;
            assert_eq!(
                c.classes.classes.len(),
                1,
                "the multiclass class was removed"
            );
            assert_eq!(c.classes.classes[0].class.to_string(), "Fighter");
            assert!(c.level_grants.iter().all(|g| g.class_pos == 0));
            assert!(c.level_grants.iter().all(|g| g.class_index != "wizard"));
        });
    }

    #[gpui::test]
    fn cancelling_the_chained_feat_picker_cancels_the_whole_level_up(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= enter enter enter");
        cx.run_until_parked();
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "= enter enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).picker.is_some()));
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(v.picker.is_none(), "esc closes the picker");
            assert!(
                v.pending_levelup.is_none(),
                "the pending level-up was dropped"
            );
            let c = &v.doc.character;
            assert_eq!(c.classes[0].get_level(), 3, "the level was NOT applied");
            assert_eq!(c.health.max, hp0, "HP untouched");
        });
    }

    #[gpui::test]
    fn add_class_is_gated_by_multiclass_prerequisites(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // All-10 default sheet: wizard needs INT 13 — the pick is refused.
        cx.simulate_keystrokes(window.into(), "m");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).picker.is_some()),
            "m opens the class picker"
        );
        cx.simulate_input(window.into(), "wizard");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert_eq!(v.doc.character.classes.classes.len(), 1);
            assert!(v.picker.is_none(), "picker closed after the refusal");
        });
    }

    #[gpui::test]
    fn add_class_grants_the_reduced_multiclass_package(cx: &mut TestAppContext) {
        use blackletter_types::sheet::class::ClassType;
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        // Meet the wizard's INT 13 multiclass prerequisite.
        view.update(cx, |v, _| v.doc.character.ability_scores.int.base = 13);
        let profs0 = cx.read(|cx| view.read(cx).doc().character.proficiencies.specific.len());
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.max);
        cx.simulate_keystrokes(window.into(), "m");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "wizard");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            let c = &v.doc.character;
            assert_eq!(c.classes.classes.len(), 2);
            assert_eq!(c.classes.classes[1].class, ClassType::Wizard);
            assert_eq!(c.classes.classes[1].get_level(), 1);
            assert_eq!(c.classes.total_level(), 2);
            // Level-1 HP rule: full d6 + CON mod 0.
            assert_eq!(c.health.max, hp0 + 6);
            // PHB: a new class grants no skill proficiencies; the
            // wizard's multiclass proficiency set is empty anyway.
            assert_eq!(c.proficiencies.specific.len(), profs0);
            // SRD wizard level 1 feature lands.
            assert!(
                c.features
                    .inner
                    .iter()
                    .any(|f| f.name == "Spellcasting: Wizard")
                    && c.features.inner.iter().any(|f| f.name == "Arcane Recovery"),
                "SRD wizard level-1 features land"
            );
            // Multiclass caster level 1 -> two 1st-level slots.
            let slot = &c.meters.meters["spell_slot_1"];
            assert_eq!(slot.slot_number, 2);
        });
        // One ctrl-z reverts the whole multiclass.
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.classes.classes.len(), 1);
            assert_eq!(c.health.max, hp0);
        });
    }

    #[gpui::test]
    fn e_rename_type_enter_commits(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "e");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).field.is_some()),
            "field opens on e (rename moved off enter)"
        );
        cx.simulate_input(window.into(), "Minsc");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.name.clone()),
            "Minsc"
        );
    }

    #[gpui::test]
    fn enter_on_basic_opens_the_class_info_popup(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).class_info.is_some()),
            "enter on the Basic tab opens the class popup, not rename"
        );
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).class_info.is_none()),
            "esc closes the class popup"
        );
    }

    #[gpui::test]
    fn space_toggles_skill_proficiency_and_moves_the_check(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ]"); // Skills
        cx.run_until_parked();
        let before = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            c.skills.check(&Skill::Athletics, &c.ability_scores)
        });
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let (prof, after) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.skills.proficiencies.contains(Skill::Acrobatics),
                c.skills.check(&Skill::Acrobatics, &c.ability_scores),
            )
        });
        assert!(prof, "row 0 is Acrobatics (Skill::ALL is alphabetical)");
        assert_eq!(after, before + 2, "PB is +2 at level 1");
        cx.simulate_keystrokes(window.into(), "space"); // toggle back
        cx.run_until_parked();
        assert!(!cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .skills
                .proficiencies
                .contains(Skill::Acrobatics)
        }));
    }

    #[gpui::test]
    fn damage_respects_concentration_and_rest_restores(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.start_concentration("Haste", 13);
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).field.is_some()),
            "d opens the damage field"
        );
        cx.simulate_keystrokes(window.into(), "4");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).field.as_ref().unwrap().1.text().to_string()),
            "4"
        );
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let (hp, conc) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.health.current,
                c.concentrating.as_ref().map(|k| k.spell_name.clone()),
            )
        });
        assert_eq!(hp, 6, "4 bludgeoning against nothing resisted");
        // The concentration save is a real d20 roll: Haste survives on a save,
        // is broken otherwise. Either is consistent; anything else is not.
        assert!(
            conc.as_deref().is_none_or(|s| s == "Haste"),
            "concentration is kept or broken, never renamed"
        );

        // Long rest brings HP back to full.
        cx.simulate_keystrokes(window.into(), "shift-s");
        cx.run_until_parked();
        let full = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.health.current, c.max_health_total())
        });
        assert_eq!(full.0, full.1);
    }

    #[test]
    fn ability_row_shows_the_effective_score_with_racial_bonus() {
        use blackletter_types::sheet::{feature::AbilityScoreBonus, race::Race};
        // Aldric's shape: cha base 19 (17 + ASI 2) + Human's +1 living in
        // modifiers(), never in base.
        let mut c = blackletter_types::Character::default();
        c.ability_scores.cha.base = 19;
        c.race = Some(Race {
            name: "Human".into(),
            ability_bonuses: vec![AbilityScoreBonus {
                score: Score::Cha,
                bonus: 1,
            }],
            ..Default::default()
        });
        let row = ability_row_text(&c, Score::Cha);
        assert!(row.contains("20"), "effective 19+1 shown: {row}");
        assert!(row.contains("(+5)"), "{row}");
        assert!(row.contains("+1 bonus"), "{row}");
    }

    #[gpui::test]
    fn ability_plus_minus_moves_score_and_modifier(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "]"); // Abilities
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "= = = = = = = = =");
        cx.run_until_parked();
        let (base, modifier) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.ability_scores.str.base,
                c.ability_modifier_for(Score::Str),
            )
        });
        assert_eq!(base, 19, "default 10 + 9 presses");
        assert_eq!(modifier, 4);
    }

    #[gpui::test]
    fn spells_section_casts_and_toggles_prepared(cx: &mut TestAppContext) {
        use blackletter_types::{
            class::{Class, Level},
            spells::Spell,
        };
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.classes.classes.push(Class::new(Level(1), "wizard"));
                c.ability_scores.wis.base = 16;
                c.ability_modifier = Score::Wis;
                c.sync_proficiency_bonus();
                c.sync_spell_slots();
                let sp = Spell {
                    name: "shield".into(),
                    level: 1,
                    concentration: true,
                    ..Spell::default()
                };
                c.spells.spells.insert("shield".into(), sp);
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        // Slot meters live in the LEVEL 1 header now, not in rows: spend
        // both through the document so the cast below must fail.
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                if let Some(m) = c.meters.meters.get_mut("spell_slot_1") {
                    m.spent = 2;
                }
            });
        });
        cx.run_until_parked();
        // Row 0 is the shield spell row; cast with no slots left.
        cx.simulate_keystrokes(window.into(), "t");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.concentrating.is_none()),
            "a failed cast must not start concentration"
        );
        // Restore the pips, then cast: shield concentrates at DC 13.
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                if let Some(m) = c.meters.meters.get_mut("spell_slot_1") {
                    m.spent = 0;
                }
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "t");
        cx.run_until_parked();
        let snap = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.meters.meters["spell_slot_1"].spent,
                c.concentrating.as_ref().map(|k| k.spell_name.clone()),
                c.concentrating.as_ref().map(|k| k.save_dc),
            )
        });
        assert_eq!(snap.0, 1, "casting spends a slot");
        assert_eq!(snap.1.as_deref(), Some("shield"));
        assert_eq!(snap.2, Some(13), "8 + PB 2 + WIS 3");
        // Prepared toggle on the spell row (wizard = PreparedWithSpellbook).
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.spells.spells["shield"].prepared),
            "space toggles prepared for prepared casters"
        );
    }

    #[gpui::test]
    fn f_heals_through_the_amount_field(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.current);
        // Take 4 damage first so the heal isn't clamped at max HP.
        cx.simulate_keystrokes(window.into(), "d 4 enter");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "f 3 enter");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(view.read(cx).doc().character.health.current, hp0 - 4 + 3);
        });
    }

    #[gpui::test]
    fn wiki_preview_shows_the_item_delta_without_touching_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ] w");
        cx.run_until_parked();
        let wiki = cx
            .read(|cx| root.read(cx).wiki().cloned())
            .expect("wiki built");
        let (delta, known) = wiki.update(cx, |v, cx| {
            assert!(v.open_by_name(Some(WikiKind::Item), "breastplate", cx));
            let d = v.selected_detail(cx).expect("detail");
            (d.delta.clone(), d.on_sheet)
        });
        assert_eq!(known, Some(false));
        assert!(
            delta.iter().any(|l| l.contains("armor base")),
            "expected an armor-base delta, got {delta:?}"
        );
        // The live sheet is untouched: preview never mutates.
        let view = sheet(cx, &root);
        cx.read(|cx| {
            assert!(view.read(cx).doc().character.inventory.0.is_empty());
        });
    }

    #[gpui::test]
    fn wiki_f2_adds_the_entry_to_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        // Reach the wiki through the sheet-side jump (Conditions row).
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ] w");
        cx.run_until_parked();
        let wiki = cx
            .read(|cx| root.read(cx).wiki().cloned())
            .expect("wiki built");
        wiki.update(cx, |v, cx| {
            assert!(v.open_by_name(Some(WikiKind::Spell), "fireball", cx));
            v.add_selected(cx);
        });
        cx.run_until_parked();
        let view = sheet(cx, &root);
        cx.read(|cx| {
            assert!(
                view.read(cx)
                    .doc()
                    .character
                    .spells
                    .spells
                    .iter()
                    .any(|(_, s)| s.name == "Fireball"),
                "fireball imported onto the character"
            );
        });
    }

    #[gpui::test]
    fn w_jumps_the_wiki_to_the_row_entry(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        // Basic class rows jump to the class's wiki entry (user ask:
        // w on the class list opens it in the wiki).
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Wiki);
        let wiki = cx
            .read(|cx| root.read(cx).wiki().cloned())
            .expect("wiki built");
        cx.read(|cx| {
            assert_eq!(
                wiki.read(cx).selected_entry(),
                Some((blackletter_types::wiki::WikiKind::Class, "fighter".into())),
                "the sheet's class row opened its class entry"
            );
        });
        // Back to the sheet for the Conditions leg.
        cx.simulate_keystrokes(window.into(), "ctrl-1");
        cx.run_until_parked();
        // Walk to Conditions; the first row is the SRD Blinded condition.
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Wiki);
    }

    #[gpui::test]
    fn w_finds_magic_items_and_stays_on_misses(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.inventory
                    .0
                    .insert("Bag of Holding".into(), Default::default());
                c.inventory
                    .0
                    .insert("Flimflam Widget".into(), Default::default());
            });
            v.section = Section::Inventory;
            v.sel = 1; // BTree order: Flimflam Widget — no wiki entry.
        });
        // A miss must NOT switch tabs: the report lives on the sheet bar.
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| root.read(cx).mode()), Mode::Sheet);
        // A magic item resolves: the sheet's Item guess used to miss it.
        view.update(cx, |v, _cx| v.sel = 0); // Bag of Holding
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(root.read(cx).mode(), Mode::Wiki);
            let wiki = root.read(cx).wiki().expect("wiki built").read(cx);
            assert_eq!(
                wiki.selected_entry(),
                Some((WikiKind::MagicItem, "bag-of-holding".into()))
            );
        });
    }

    #[gpui::test]
    fn z_restores_the_slot_drained_by_the_last_cast(cx: &mut TestAppContext) {
        use blackletter_types::sheet::meter::Meter;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        // Seed the state a cast leaves behind: one spent slot + the
        // remembered meter name.
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.meters.meters.insert(
                    "spell_slot_1".into(),
                    Meter {
                        name: "spell_slot_1".into(),
                        slot_number: 1,
                        spent: 1,
                        ..Default::default()
                    },
                );
            });
            v.last_cast_slot = Some("spell_slot_1".into());
        });
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.meters.meters["spell_slot_1"].spent, 0);
        });
        // A second z has nothing to undo but must not panic.
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
    }

    #[gpui::test]
    fn z_in_spells_restores_the_cursors_level_slot(cx: &mut TestAppContext) {
        use blackletter_types::sheet::meter::Meter;
        use blackletter_types::sheet::spells::Spell;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        // A level-1 spell on the sheet, one spent L1 slot, and a
        // remembered L2 meter: z on the L1 row must restore L1 (the
        // cursor's section), not the remembered L2 (user bug
        // 2026-12-13: z restored the LAST cast regardless of section).
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                let sp = Spell {
                    name: "Magic Missile".into(),
                    level: 1,
                    ..Default::default()
                };
                c.spells.spells.insert("Magic Missile".into(), sp);
                c.meters.meters.insert(
                    "spell_slot_1".into(),
                    Meter {
                        name: "spell_slot_1".into(),
                        slot_number: 1,
                        spent: 1,
                        ..Default::default()
                    },
                );
                c.meters.meters.insert(
                    "spell_slot_2".into(),
                    Meter {
                        name: "spell_slot_2".into(),
                        slot_number: 1,
                        spent: 1,
                        ..Default::default()
                    },
                );
            });
            v.last_cast_slot = Some("spell_slot_2".into());
        });
        // Walk to the Spells section (Basic..Spells = 4 gates).
        cx.simulate_keystrokes(window.into(), "] ] ] ]");
        cx.run_until_parked();
        // Cursor on the first spell row (row 0 is the L1 spell).
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(c.meters.meters["spell_slot_1"].spent, 0, "L1 restored");
            assert_eq!(c.meters.meters["spell_slot_2"].spent, 1, "L2 untouched");
        });
    }

    #[gpui::test]
    fn purse_plus_minus_nudge_the_selected_coin(cx: &mut TestAppContext) {
        // Regression (user bug 2026-12-13): +/- did nothing on the
        // Purse tab — on_level_up's section whitelist predated the
        // section and fell through to "+ does nothing on this tab".
        use blackletter_types::sheet::purse::Purse;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| v.doc.edit(|c| c.purse = Purse::from_gold(10)));
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
        cx.run_until_parked();
        // Down to the gp row (pp, gp), then nudge.
        cx.simulate_keystrokes(window.into(), "j + + -");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.gp, 11, "+ + - on the gp row: 10 -> 11");
            assert_eq!(p.pp, 0, "the cursor is on gp, not pp");
        });
    }

    #[gpui::test]
    fn purse_spend_breaks_a_coin_with_smart_change(cx: &mut TestAppContext) {
        use blackletter_types::sheet::purse::Purse;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| v.doc.edit(|c| c.purse = Purse::from_gold(1)));
        // Walk to the Purse tab (Basic..Purse = 6 gates).
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section), Section::Purse);
        // Spend 1 sp (10 cp): the gp breaks, change comes back in
        // silver (the user's smart-change ruling).
        cx.simulate_keystrokes(window.into(), "x 1s enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.gp, 0);
            assert_eq!(p.sp, 9, "smart change: 9 sp, not 90 cp");
            assert_eq!(p.ledger.last().unwrap().note, "Spent");
        });
        // Spend more than the purse holds: refused, nothing moves.
        cx.simulate_keystrokes(window.into(), "x 5g enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.sp, 9, "a refused payment pays nothing");
        });
    }

    #[gpui::test]
    fn purse_break_consolidate_and_gem_sale(cx: &mut TestAppContext) {
        use blackletter_types::sheet::purse::{Coin, Purse};
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.purse = Purse {
                    gp: 2,
                    sp: 145,
                    ..Default::default()
                };
                c.purse.add_treasure("Bloodstone", 2, 50 * 100);
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ]");
        cx.run_until_parked();
        // Row 3 = sp: space breaks one silver into ten copper.
        cx.simulate_keystrokes(window.into(), "j j j space");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.sp, 144);
            assert_eq!(p.cp, 10, "one sp broke into ten cp");
        });
        // c consolidates every full stack.
        cx.simulate_keystrokes(window.into(), "c");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            // Full cascade: 10 cp -> 1 sp; 145 sp -> 14 gp + 5 sp;
            // 16 gp -> 1 pp + 6 gp. Breaking never changed the value.
            assert_eq!(p.pp, 1);
            assert_eq!(p.gp, 6);
            assert_eq!(p.sp, 5);
            assert_eq!(p.cp, 0);
            assert_eq!(p.total_cp(), 2 * 100 + 145 * 10, "value preserved");
        });
        // Walk to the Bloodstone row (5 coins + header row index 5 is
        // the first gem) and sell one with s.
        cx.simulate_keystrokes(window.into(), "j j");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "s");
        cx.run_until_parked();
        cx.read(|cx| {
            let p = &view.read(cx).doc().character.purse;
            assert_eq!(p.treasures.len(), 1);
            assert_eq!(p.gp, 56, "50 gp credited onto the 6 gp held");
            assert_eq!(p.ledger.last().unwrap().note, "Sold 1x Bloodstone");
        });
        let _ = Coin::Gp;
    }

    #[gpui::test]
    fn dice_tray_rolls_all_kinds(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        // Attack with advantage: "a" opens the prompt, "a" marks adv.
        cx.simulate_keystrokes(window.into(), "a a enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert_eq!(log.len(), 1, "{log:?}");
        // NB: a natural 20 appends " CRIT!" after the (adv) marker, so
        // match the marker with contains, not ends_with (flaky otherwise).
        assert!(
            log[0].starts_with("attack ") && log[0].contains("(adv)"),
            "{log:?}"
        );
        // Save.
        cx.simulate_keystrokes(window.into(), "v d e x enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert!(
            log.last().is_some_and(|l| l.starts_with("Dex save")),
            "{log:?}"
        );
        // Check by skill prefix.
        cx.simulate_keystrokes(window.into(), "c p e r enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert!(
            log.last()
                .is_some_and(|l| l.starts_with("Perception check")),
            "{log:?}"
        );
        // Damage expression with a type: resisted/vulnerable/no effect.
        cx.simulate_keystrokes(window.into(), "x 2 d 6 enter");
        cx.run_until_parked();
        let log = cx.read(|cx| view.read(cx).roll_log.clone());
        assert!(log.last().is_some_and(|l| l.starts_with("2d6:")), "{log:?}");
        assert_eq!(log.len(), 4);
    }

    #[gpui::test]
    fn inventory_add_equip_and_quantity(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ]"); // Inventory
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Inventory);
        // Row 0 is the add-item row on an empty inventory.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d a g g e r enter");
        cx.run_until_parked();
        let items = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .inventory
                .0
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert_eq!(items, vec!["dagger".to_string()]);
        // +/- adjusts quantity; - back to zero removes.
        cx.simulate_keystrokes(window.into(), "+");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.inventory.0["dagger"].quantity),
            2
        );
        // space on the item equips it.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).doc().character.inventory.0["dagger"].equipped));
        cx.simulate_keystrokes(window.into(), "- -");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).doc().character.inventory.0.is_empty()));
    }

    #[gpui::test]
    fn massive_overflow_kills_instantly(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        // Default sheet: 10 max HP. 30 damage -> overflow 20 >= 10: dead.
        cx.simulate_keystrokes(window.into(), "d 3 0 enter");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).doc().character.is_dead()));
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            0
        );
        // Undo revives the whole event.
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        assert!(!cx.read(|cx| view.read(cx).doc().character.is_dead()));
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            10
        );
    }

    #[gpui::test]
    fn combat_hit_dice_and_death_saves(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        // Damage down to 4/10, then spend the single d10 hit die.
        cx.simulate_keystrokes(window.into(), "d 4 enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            6
        );
        // Add 5 temp HP, apply 6 damage, health should be 6 (prev test) - 1 and temp HP should be zero
        cx.simulate_keystrokes(window.into(), "j j + + + + +");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d 6 enter");
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.health.current),
            5
        );
        assert_eq!(cx.read(|cx| view.read(cx).doc().character.health.bonus), 0);
        // Row 8 = spend hit die (j x6 from row 2).
        cx.simulate_keystrokes(window.into(), "j j j j j j");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 8);
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let (hp, dice) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.health.current, c.classes.classes[0].healing_die_remaining)
        });
        assert!(hp > 5, "hit die healed ({hp})");
        assert_eq!(dice, 0, "the L1 die is spent");
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.classes.classes[0].healing_die_remaining),
            0,
            "no dice left to spend"
        );
        // z on the hit-die row refunds the last die and takes back the
        // heal (user bug 2026-12-13: the tooltip promised this, it
        // never worked).
        let healed_hp = cx.read(|cx| view.read(cx).doc().character.health.current);
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        let (hp2, dice2) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.health.current, c.classes.classes[0].healing_die_remaining)
        });
        assert_eq!(dice2, 1, "the die comes back");
        assert!(
            hp2 < healed_hp,
            "the heal is taken back ({hp2} < {healed_hp})"
        );
        // Row 9 = death save roll. While standing (HP > 0) the roll is
        // REFUSED (2026-11-29: the engine resets pips at HP > 0, which
        // looked like a flip-flopping counter), so pips stay at zero.
        cx.simulate_keystrokes(window.into(), "j");
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            assert_eq!(
                c.death_saves.successes + c.death_saves.failures,
                0,
                "no pips from a death save rolled while standing"
            );
            assert!(c.health.current > 0, "the refused roll changed nothing");
        });
        // Down at 0 HP: the roll records a pip (or a nat 20 revives, or
        // a third success stabilizes — any of those is consistent).
        view.update(cx, |v, _| v.doc.edit(|c| c.health.current = 0));
        let hp_before = cx.read(|cx| view.read(cx).doc().character.health.current);
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let (ds, hp_after) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (c.death_saves, c.health.current)
        });
        // RNG branches: a pip is recorded; a nat 20 revives (regain 1 HP,
        // pips reset) or stabilizes — both leave no pips behind, so ANY HP
        // change and `stable` are accepted alternates (flaky-proof).
        assert!(
            ds.successes + ds.failures > 0 || ds.stable || hp_after != hp_before,
            "a save was recorded, a nat 20 moved HP, or stabilized"
        );
        cx.simulate_keystrokes(window.into(), "S"); // shift-S long rest
        cx.run_until_parked();
        let ds = cx.read(|cx| view.read(cx).doc().character.death_saves);
        assert_eq!(
            ds.successes + ds.failures,
            0,
            "long rest clears death saves"
        );
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.classes.classes[0].healing_die_remaining),
            1,
            "long rest regains the spent die"
        );
    }

    #[gpui::test]
    fn conditions_add_tick_and_remove(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]"); // Conditions
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Conditions);
        // Row 0 is Blinded in the picker: apply it, then set a 2-round timer.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 0);
        assert!(cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .iter()
                .any(|c| c.kind.to_string() == "Blinded")
        }));
        cx.simulate_keystrokes(window.into(), "+ +");
        cx.run_until_parked();
        // Two ticks expire it; the third tick would leave nothing to remove.
        cx.simulate_keystrokes(window.into(), "t t");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view
                .read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .is_empty()),
            "expired conditions are removed by tick_conditions"
        );
        // Space again removes the condition.
        cx.simulate_keystrokes(window.into(), "space t");
        cx.run_until_parked();
        assert!(cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .iter()
                .any(|c| c.kind.to_string() == "Blinded")
        }));
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .is_empty()
        }));
    }

    #[gpui::test]
    fn proficiency_toggles_and_xp_row(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ]"); // Skills & Saves
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Skills);
        // Walk to the first PROFICIENCIES row (24).
        cx.simulate_keystrokes(
            window.into(),
            "j j j j j j j j j j j j j j j j j j j j j j j j",
        );
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 24);
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| {
                view.read(cx)
                    .doc()
                    .character
                    .proficiencies
                    .armor
                    .contains(ArmorProf::Light)
            }),
            "space toggles light armor on"
        );
        // XP row lives at the bottom of Combat.
        cx.simulate_keystrokes(window.into(), "]"); // Combat
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "j j j j j j j j j j");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "+");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).doc().character.xp), 100);
    }

    #[gpui::test]
    fn selection_scrolls_into_view(cx: &mut TestAppContext) {
        // Short window: the Skills list (~34 rows) cannot fit, so the
        // viewport must follow the selection (user ruling 2026-11-24).
        let (window, root) =
            open_sheet_sized(cx, None, Some(gpui::size(gpui::px(900.), gpui::px(420.))));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ]"); // Skills & Saves
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).scroll_offset_y()) > -40.,
            "a fresh section starts at the top (within padding slack)"
        );
        // Walk to the first PROFICIENCIES row (24).
        cx.simulate_keystrokes(
            window.into(),
            "j j j j j j j j j j j j j j j j j j j j j j j j",
        );
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 24);
        assert!(
            cx.read(|cx| view.read(cx).scroll_offset_y()) < 0.,
            "selection past the viewport bottom must scroll the list"
        );
        // Section switches reset the viewport to the top.
        cx.simulate_keystrokes(window.into(), "]"); // Combat
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).scroll_offset_y()) > -40.,
            "section switch resets the viewport to the top"
        );
    }

    #[gpui::test]
    fn focus_survives_section_navigation(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let _view = sheet(cx, &root);
        let before = window
            .update(cx, |_, window, cx| window.focused(cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        let after = window
            .update(cx, |_, window, cx| window.focused(cx))
            .unwrap();
        assert_eq!(before, after, "focus must not move on section change");
    }

    #[gpui::test]
    fn tab_walks_sections(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Basic);
        cx.simulate_keystrokes(window.into(), "] ]");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Skills);
        cx.simulate_keystrokes(window.into(), "[");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Abilities);
    }

    // ---- SRD pickers (plan Task 4.2) ----

    #[gpui::test]
    fn sheet_field_backspace_edits_the_prompt(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "d"); // damage prompt
        cx.run_until_parked();
        cx.simulate_input(window.into(), "45");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "backspace"); // "45" -> "4"
        cx.run_until_parked();
        let hp0 = cx.read(|cx| view.read(cx).doc().character.health.current);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let hp1 = cx.read(|cx| view.read(cx).doc().character.health.current);
        assert_eq!(hp0 - hp1, 4, "backspace must edit the field before commit");
    }

    #[gpui::test]
    fn spell_picker_adds_a_spell_via_the_conversion(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).picker.is_some()),
            "/ opens the spell picker"
        );
        cx.simulate_input(window.into(), "water walk");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let spells = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .spells
                .spells
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert!(
            spells.iter().any(|s| s == "Water Walk"),
            "Water Walk must be in the spellbook: {spells:?}"
        );
        assert!(
            cx.read(|cx| view.read(cx).picker.is_none()),
            "picker dismisses after picking"
        );
    }

    #[gpui::test]
    fn shift_r_swaps_a_clockwork_table_spell(cx: &mut TestAppContext) {
        // Blessing of the Clockwork in the sheet: `R` on an expanded-
        // table spell opens a picker of legal same-level replacements,
        // trades the spells, and RECORDS the swap so later retroactive
        // table grants (level-up) never resurrect the traded-away one.
        // The pack fixture lives in a throwaway temp dir the test owns.
        let dir =
            std::env::temp_dir().join(format!("blackletter-swap-pack-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Subclasses.json"),
            r#"[{"index":"clockwork-soul","name":"Clockwork Soul","class":{"index":"warlock","name":"Warlock","url":"/api/2014/classes/warlock"},"subclass_flavor":"Otherworldly Patron","desc":["probe"],"spells":[{"prerequisites":[{"index":"level-1","name":"Level 1","type":"level"}],"spell":{"index":"burning-hands","name":"Burning Hands","url":""}},{"prerequisites":[{"index":"level-1","name":"Level 1","type":"level"}],"spell":{"index":"command","name":"Command","url":""}}],"url":""}]"#,
        )
        .unwrap();
        let mut raw = test_corpus_owned();
        raw.merge_dir(&dir).expect("swap pack merges");
        std::fs::remove_dir_all(&dir).ok();
        let corpus = Arc::new(raw);
        let (window, root) = open_sheet_with(cx, Some(corpus.clone()));
        let view = sheet(cx, &root);
        // Seat the character as a Clockwork Soul warlock with the table
        // spells granted (the level-up flow's own grant call).
        view.update(cx, |v, _| {
            v.doc.edit(move |c| {
                c.classes.classes[0].set_class("warlock");
                c.classes.classes[0].set_level(2);
                c.classes.classes[0].subclass = "clockwork-soul".into();
                let _ = c.grant_subclass_spells(&corpus, "clockwork-soul", 2);
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        let row = cx.read(|cx| {
            view.read(cx)
                .spell_rows()
                .iter()
                .position(|(n, _)| n == "Burning Hands")
                .expect("table spell on the sheet")
        });
        view.update(cx, |v, _| v.sel = row);
        cx.simulate_keystrokes(window.into(), "shift-r");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).picker.is_some()),
            "R opens the replacement picker on a table spell"
        );
        let rows = cx.read(|cx| {
            view.read(cx)
                .picker
                .as_ref()
                .unwrap()
                .read(cx)
                .row_indexes()
        });
        assert!(
            rows.iter().any(|r| r == "expeditious-retreat"),
            "legal L1 transmutation wizard-list spell offered: {rows:?}"
        );
        assert!(
            !rows.iter().any(|r| r == "command"),
            "already-learned spells stay out of the replacement list"
        );
        assert!(
            !rows.iter().any(|r| r == "fireball"),
            "wrong-level spells stay out"
        );
        cx.simulate_input(window.into(), "expeditious");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let (spells, swaps) = cx.read(|cx| {
            let c = &view.read(cx).doc().character;
            (
                c.spells.spells.keys().cloned().collect::<Vec<_>>(),
                c.expanded_swaps.clone(),
            )
        });
        assert!(
            spells.iter().any(|s| s == "Expeditious Retreat"),
            "replacement learned: {spells:?}"
        );
        assert!(
            !spells.iter().any(|s| s == "Burning Hands"),
            "table spell traded away: {spells:?}"
        );
        assert_eq!(
            swaps,
            vec![blackletter_types::sheet::ExpandedSwap {
                from: "Burning Hands".into(),
                to: "expeditious-retreat".into(),
            }],
            "the swap is recorded on the sheet"
        );
    }

    #[gpui::test]
    fn the_custom_form_adds_a_spell_to_the_library(cx: &mut TestAppContext) {
        // Task 4.3 slice C: `n` opens the add-menu, ctrl-s lands the entry
        // in the library entity (and, with a path configured, on disk).
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "n");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).form.is_some()),
            "n opens the custom-entry form in the Spells section"
        );
        // enter edits the name row; type; enter commits; ctrl-s saves.
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "Moonfire Bolt");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter ctrl-s");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).form.is_none()),
            "form dismisses after saving"
        );
        let spells = cx.read(|cx| {
            root.read(cx)
                .library()
                .read(cx)
                .spells
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert_eq!(spells, vec!["Moonfire Bolt"], "library holds the new spell");
        // And it shows up in the picker straight away.
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "moonfire");
        cx.run_until_parked();
        let rows = cx.read(|cx| {
            view.read(cx)
                .picker
                .as_ref()
                .map(|p| p.read(cx).row_indexes())
                .unwrap_or_default()
        });
        assert_eq!(rows, vec!["custom:Moonfire Bolt"]);
    }

    #[gpui::test]
    fn the_library_file_caches_added_content(cx: &mut TestAppContext) {
        // The user's rule: anything added is cached and shows up in future
        // sessions. Drive the form with a real library path in a temp dir.
        let dir = std::env::temp_dir().join(format!("bl_form_lib_{}", std::process::id()));
        let path = dir.join("nested/library.json");
        cx.update(|cx| {
            cx.bind_keys(crate::root::keybindings());
            cx.bind_keys(keybindings());
            cx.bind_keys(crate::field::field_keys(crate::dungeon_view::FIELD_CTX));
            cx.bind_keys(crate::picker::picker_keys());
            cx.bind_keys(crate::form::form_keys());
            crate::autosave::Autosave::init(cx);
        });
        let window = cx.add_window(|_, cx| {
            RootView::new(
                cx,
                Session::default(),
                None,
                Some(test_corpus()),
                Library::default(),
                Some(path.clone()),
                None,
            )
        });
        window
            .update(cx, |view, window, cx| window.focus(view.focus_handle(), cx))
            .unwrap();
        let root = window.root(cx).unwrap();
        let _ = window.update(cx, |view, window, cx| view.ensure_sheet(window, cx));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "n");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "Ember Lance");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter ctrl-s");
        cx.run_until_parked();
        let back = Library::load(&path).expect("library file was written");
        assert!(
            back.spells.contains_key("Ember Lance"),
            "the add is cached on disk"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = view;
    }

    #[gpui::test]
    fn a_library_spell_flows_through_the_picker(cx: &mut TestAppContext) {
        // Task 4.3: custom content rides the same picker as SRD content.
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        root.update(cx, |root, cx| {
            root.library().update(cx, |lib, _| {
                lib.spells.insert(
                    "Moonfire Bolt".into(),
                    blackletter_types::sheet::spells::Spell {
                        name: "Moonfire Bolt".into(),
                        level: 4,
                        ..Default::default()
                    },
                );
            });
        });
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "moonfire");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let spells = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .spells
                .spells
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert!(
            spells.iter().any(|s| s == "Moonfire Bolt"),
            "library spell must land in the spellbook: {spells:?}"
        );
    }

    #[gpui::test]
    fn race_picker_sets_typed_race_fields_from_the_srd(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "/"); // Basic -> race
        cx.run_until_parked();
        cx.simulate_input(window.into(), "dwarf");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let race = cx.read(|cx| view.read(cx).doc().character.race.clone());
        let race = race.expect("race set from the picker");
        assert_eq!(race.name, "Dwarf");
        assert_eq!(race.speed, Some(25));
        assert!(
            race.ability_bonuses
                .iter()
                .any(|b| b.score == Score::Con && b.bonus == 2),
            "Dwarf carries its typed CON bonus"
        );
    }

    #[gpui::test]
    fn picker_escape_cancels_without_touching_the_sheet(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "dwarf");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).picker.is_none()));
        // The fresh sheet's default Elf race is untouched (no Dwarf import).
        assert_eq!(
            cx.read(|cx| {
                view.read(cx)
                    .doc()
                    .character
                    .race
                    .as_ref()
                    .map(|r| r.name.clone())
            }),
            Some("Elf".to_string())
        );
        // Focus returns to the sheet: a sheet chord still works.
        cx.simulate_keystrokes(window.into(), "]");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).section()), Section::Abilities);
    }

    #[gpui::test]
    fn inventory_picker_adds_an_srd_item(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ]"); // Inventory
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "/");
        cx.run_until_parked();
        cx.simulate_input(window.into(), "flail");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let items = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .inventory
                .0
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        });
        assert!(items.iter().any(|i| i == "Flail"), "items: {items:?}");
    }

    // ---- live-bug pass 2026-11-29 ----

    #[gpui::test]
    fn feature_charges_spend_and_z_restores(cx: &mut TestAppContext) {
        use blackletter_types::feature::{Effect, Feature};
        use blackletter_types::meter::{Meter, RestoreTime};
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.meters.meters.insert(
                    "test_charge".into(),
                    Meter::new(
                        "test_charge".into(),
                        2,
                        RestoreTime {
                            short_rest: true,
                            long_rest: true,
                        },
                    ),
                );
                c.features.inner.push(Feature {
                    roll_triggers: Vec::new(),
                    name: "Test Charge".into(),
                    source: None,
                    effects: vec![Effect::Meter(c.meters.meters["test_charge"].clone())],
                });
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ]"); // Features
        cx.run_until_parked();
        // Row 0 = Test Charge: space spends one charge.
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
            1,
            "space spends a charge"
        );
        // z restores the charge just spent (mirrors the Spells tab).
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
            0,
            "z restores the last spent charge"
        );
        // A second z has nothing left to restore (one restore per spend).
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
            0,
            "z does not over-restore"
        );
    }

    #[gpui::test]
    fn level_up_only_opens_from_the_basic_tab(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "=");
        cx.run_until_parked();
        cx.read(|cx| {
            let v = view.read(cx);
            assert!(
                v.levelup.is_none(),
                "no level-up screen opens from another tab"
            );
            assert_eq!(
                v.doc.character.classes[0].get_level(),
                1,
                "no silent level bump outside Basic"
            );
        });
    }

    #[gpui::test]
    fn manual_death_saves_on_the_combat_rows(cx: &mut TestAppContext) {
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ]"); // Combat
        cx.run_until_parked();
        // Row 11: successes via +.
        cx.simulate_keystrokes(window.into(), "j j j j j j j j j j j");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).sel), 11);
        cx.simulate_keystrokes(window.into(), "+ +");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.death_saves.successes),
            2,
            "+/- sets successes manually"
        );
        // Row 12: failures via +.
        cx.simulate_keystrokes(window.into(), "j +");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).doc().character.death_saves.failures),
            1,
            "+/- sets failures manually"
        );
        // Row 13: space toggles stable.
        cx.simulate_keystrokes(window.into(), "j space");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.death_saves.stable),
            "space toggles stable"
        );
        // A third success on row 11 auto-stabilizes.
        cx.simulate_keystrokes(window.into(), "k k +");
        cx.run_until_parked();
        cx.read(|cx| {
            let ds = &view.read(cx).doc().character.death_saves;
            assert_eq!(ds.successes, 3);
            assert!(ds.stable, "three successes stabilize");
        });
        // Undo walks every manual change back.
        cx.simulate_keystrokes(window.into(), "ctrl-z ctrl-z ctrl-z ctrl-z ctrl-z");
        cx.run_until_parked();
        cx.read(|cx| {
            let ds = &view.read(cx).doc().character.death_saves;
            assert_eq!(ds.successes, 0);
            assert_eq!(ds.failures, 0);
            assert!(!ds.stable);
        });
    }

    #[gpui::test]
    fn d_removes_a_known_spell(cx: &mut TestAppContext) {
        use blackletter_types::spells::Spell;
        let (window, root) = open_sheet(cx);
        let view = sheet(cx, &root);
        view.update(cx, |v, _| {
            v.doc.edit(|c| {
                c.spells.spells.insert(
                    "shield".into(),
                    Spell {
                        name: "shield".into(),
                        level: 1,
                        ..Default::default()
                    },
                );
            });
        });
        cx.simulate_keystrokes(window.into(), "] ] ] ]"); // Spells
        cx.run_until_parked();
        // No slot meters on this sheet (no casting class), so row 0 is
        // the spell row. One D arms, the second removes.
        cx.simulate_keystrokes(window.into(), "shift-d");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view
                .read(cx)
                .doc()
                .character
                .spells
                .spells
                .contains_key("shield")),
            "one D only arms"
        );
        cx.simulate_keystrokes(window.into(), "shift-d");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view.read(cx).doc().character.spells.spells.is_empty()),
            "the second D removes the spell"
        );
        cx.simulate_keystrokes(window.into(), "ctrl-z");
        cx.run_until_parked();
        assert!(
            cx.read(|cx| view
                .read(cx)
                .doc()
                .character
                .spells
                .spells
                .contains_key("shield")),
            "undo restores it"
        );
    }

    #[gpui::test]
    fn conditions_fold_out_their_descriptions(cx: &mut TestAppContext) {
        let (window, root) = open_sheet_with(cx, Some(test_corpus()));
        let view = sheet(cx, &root);
        cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ] ]"); // Conditions
        cx.run_until_parked();
        // Applying a condition stores the SRD text on it (fold-out source).
        cx.simulate_keystrokes(window.into(), "space");
        cx.run_until_parked();
        let desc = cx.read(|cx| {
            view.read(cx)
                .doc()
                .character
                .conditions
                .conditions
                .iter()
                .find(|c| c.kind.to_string() == "Blinded")
                .map(|c| c.desc.clone())
                .unwrap_or_default()
        });
        assert!(desc.contains("can't see"), "SRD text stored: {desc:?}");
        // enter folds the description out (and back).
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).expanded),
            Some((Section::Conditions, 0))
        );
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).expanded), None);
    }

    /// The companion steppers are a pair, and the choice keys walk both
    /// ways: `-` wounds, `=` heals, `t`/`T` cycle the caster's runtime
    /// choice forward and back, `u`/`z` spend and restore the
    /// companion's own charge.
    #[gpui::test]
    fn companion_keys_wound_heal_and_cycle_both_ways(cx: &mut TestAppContext) {
        use blackletter_types::database::companion::{
            ActionKind, DatabaseCompanion, StatTerm, SummonRule,
        };
        use blackletter_types::database::reference::Reference;
        use blackletter_types::sheet::companion::Companion;
        use blackletter_types::sheet::meter::Meter;

        let mut corpus = test_corpus_owned();
        corpus.companions.push(DatabaseCompanion {
            index: "gym-spirit".into(),
            name: "Gym Spirit".into(),
            class: Reference {
                index: "wizard".into(),
                name: "Wizard".into(),
                url: String::new(),
            },
            level: 1,
            size: "Tiny".into(),
            creature_type: "beast".into(),
            spirit_choice: true,
            ac: vec![StatTerm::Flat(11)],
            hp: vec![StatTerm::Flat(10)],
            summon: Some(SummonRule {
                action: ActionKind::Bonus,
                range_ft: 30,
                meter: Some("Summon Spirit".into()),
                ..Default::default()
            }),
            meters: vec![Meter::new("Summon Spirit".into(), 1, Default::default())],
            ..Default::default()
        });
        corpus.build_indexes();
        let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                let mut k = Companion {
                    index: "gym-spirit".into(),
                    name: "Gym Spirit".into(),
                    owner_class: "wizard".into(),
                    summoned: true,
                    ..Default::default()
                };
                k.meters.meters.insert(
                    "Summon Spirit".into(),
                    Meter::new("Summon Spirit".into(), 1, Default::default()),
                );
                c.companions.companions.push(k);
            });
            v.section = Section::Companions;
            v.sel = 0;
        });
        let state = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let k = &view.read(cx).doc().character.companions.companions[0];
                (
                    k.damage_taken,
                    k.spirit_type.clone(),
                    k.meters.meters["Summon Spirit"].spent,
                )
            })
        };
        assert_eq!(state(cx), (0, None, 0), "fresh row");
        cx.simulate_keystrokes(window.into(), "- -");
        cx.run_until_parked();
        assert_eq!(state(cx).0, 2, "`-` wounds");
        cx.simulate_keystrokes(window.into(), "=");
        cx.run_until_parked();
        assert_eq!(state(cx), (1, None, 0), "`=` heals");
        cx.simulate_keystrokes(window.into(), "t");
        cx.run_until_parked();
        assert_eq!(state(cx).1.as_deref(), Some("Celestial"), "`t` steps up");
        cx.simulate_keystrokes(window.into(), "shift-t shift-t");
        cx.run_until_parked();
        assert_eq!(
            state(cx).1.as_deref(),
            Some("Fiend"),
            "`T` walks the list backwards"
        );
        cx.simulate_keystrokes(window.into(), "u");
        cx.run_until_parked();
        assert_eq!(state(cx).2, 1, "`u` spends the charge");
        cx.simulate_keystrokes(window.into(), "z");
        cx.run_until_parked();
        assert_eq!(state(cx).2, 0, "`z` restores it");
    }

    /// g / G reshape a spell-granted minion through the forms open to
    /// this caster, in both directions.
    #[gpui::test]
    fn g_and_shift_g_cycle_the_summoned_form(cx: &mut TestAppContext) {
        use blackletter_types::database::companion::{DatabaseCompanion, StatTerm};
        use blackletter_types::database::reference::Reference;
        use blackletter_types::sheet::class::{Class, Level};
        use blackletter_types::sheet::companion::Companion;

        let mut corpus = test_corpus_owned();
        for (ix, nm) in [("gym-form-a", "Form A"), ("gym-form-b", "Form B")] {
            corpus.companions.push(DatabaseCompanion {
                index: ix.into(),
                name: nm.into(),
                class: Reference {
                    index: "wizard".into(),
                    name: "Wizard".into(),
                    url: String::new(),
                },
                level: 1,
                spell: Some("find-familiar".into()),
                size: "Tiny".into(),
                creature_type: "beast".into(),
                ac: vec![StatTerm::Flat(11)],
                hp: vec![StatTerm::Flat(10)],
                ..Default::default()
            });
        }
        corpus.build_indexes();
        let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.classes.classes.push(Class::new(Level(1), "wizard"));
                c.sync_spell_slots();
                c.companions.companions.push(Companion {
                    index: "gym-form-a".into(),
                    name: "Form A".into(),
                    owner_class: "wizard".into(),
                    spell: Some("find-familiar".into()),
                    summoned: true,
                    ..Default::default()
                });
            });
            v.section = Section::Companions;
            v.sel = 0;
        });
        let held = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                view.read(cx).doc().character.companions.companions[0]
                    .index
                    .clone()
            })
        };
        cx.simulate_keystrokes(window.into(), "g");
        cx.run_until_parked();
        assert_eq!(held(cx), "gym-form-b", "`g` adopts the next form");
        cx.simulate_keystrokes(window.into(), "shift-g");
        cx.run_until_parked();
        assert_eq!(held(cx), "gym-form-a", "`G` walks back");
    }

    /// `w` on a companion row lands on the monster block the sheet is
    /// standing in, not on the companion row's display name.
    #[gpui::test]
    fn w_on_a_companion_row_opens_its_monster_block(cx: &mut TestAppContext) {
        use blackletter_types::database::companion::{DatabaseCompanion, StatBlock, StatTerm};
        use blackletter_types::database::reference::Reference;
        use blackletter_types::sheet::companion::Companion;

        let mut corpus = test_corpus_owned();
        corpus.companions.push(DatabaseCompanion {
            index: "gym-zombie".into(),
            name: "Gym Zombie".into(),
            class: Reference {
                index: "wizard".into(),
                name: "Wizard".into(),
                url: String::new(),
            },
            level: 3,
            spell: Some("animate-dead".into()),
            stat_block: StatBlock::Monster("zombie".into()),
            ac: vec![StatTerm::Flat(8)],
            hp: vec![StatTerm::Flat(22)],
            ..Default::default()
        });
        corpus.build_indexes();
        let (window, root) = open_sheet_with(cx, Some(Arc::new(corpus)));
        let view = sheet(cx, &root);
        view.update(cx, |v, _cx| {
            v.doc.edit(|c| {
                c.companions.companions.push(Companion {
                    index: "gym-zombie".into(),
                    name: "Gym Zombie".into(),
                    owner_class: "wizard".into(),
                    spell: Some("animate-dead".into()),
                    summoned: true,
                    ..Default::default()
                });
            });
            v.section = Section::Companions;
            v.sel = 0;
        });
        cx.simulate_keystrokes(window.into(), "w");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(root.read(cx).mode(), Mode::Wiki);
            let wiki = root.read(cx).wiki().expect("wiki built").read(cx);
            assert_eq!(
                wiki.selected_entry(),
                Some((WikiKind::Monster, "zombie".into())),
                "the SRD Zombie block, not \"Gym Zombie\""
            );
        });
    }
}
