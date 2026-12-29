//! The modes slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    pub(super) fn on_mode_sheet(
        &mut self,
        _: &ModeSheet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(Mode::Sheet, window, cx);
    }

    pub(super) fn on_mode_dungeon(
        &mut self,
        _: &ModeDungeon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(Mode::Dungeon, window, cx);
    }

    pub(super) fn on_mode_wiki(
        &mut self,
        _: &ModeWiki,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(Mode::Wiki, window, cx);
    }

    pub(super) fn on_mode_workshop(
        &mut self,
        _: &ModeWorkshop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(Mode::Workshop, window, cx);
    }

    pub(super) fn on_workshop_prev_sub(
        &mut self,
        _: &WorkshopPrevSub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_workshop_sub(-1, window, cx);
    }

    pub(super) fn on_workshop_next_sub(
        &mut self,
        _: &WorkshopNextSub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_workshop_sub(1, window, cx);
    }

    pub(super) fn cycle_workshop_sub(
        &mut self,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // [ and ] are bound at the root context; everywhere else they
        // belong to another view (or nothing) — no-op here.
        if self.mode != Mode::Workshop || self.wizard.is_some() {
            return;
        }
        let idx = match self.workshop_tab {
            WorkshopTab::Planner => 0,
            WorkshopTab::Inspector => 1,
            WorkshopTab::Staging => 2,
            WorkshopTab::Monsters => 3,
        };
        self.workshop_tab = match (idx + dir + 4) % 4 {
            0 => WorkshopTab::Planner,
            1 => WorkshopTab::Inspector,
            2 => WorkshopTab::Staging,
            _ => WorkshopTab::Monsters,
        };
        match self.workshop_tab {
            WorkshopTab::Planner => self.ensure_planner(window, cx),
            WorkshopTab::Monsters => self.ensure_monster_workshop(window, cx),
            _ => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }
}
