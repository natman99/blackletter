//! The library slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;
use crate::sheet_view::diffs::diff_modifiers;

impl SheetView {
    /// Which picker `/` opens from each section.
    pub(super) fn kind_for_section(section: Section) -> Option<PickKind> {
        match section {
            Section::Basic => Some(PickKind::Race),
            Section::Spells => Some(PickKind::Spell),
            Section::Inventory => Some(PickKind::Item),
            Section::Features => Some(PickKind::Feat),
            _ => None,
        }
    }

    pub(super) fn on_open_picker(
        &mut self,
        _: &OpenPicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Self::kind_for_section(self.section) {
            Some(kind) => self.open_picker(kind, window, cx),
            None => self.report("no SRD picker in this section", cx),
        }
    }

    pub(super) fn open_picker(
        &mut self,
        kind: PickKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(super) fn on_new_custom(
        &mut self,
        _: &NewCustom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(super) fn on_form(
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
    pub(super) fn finish_library_add(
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
    pub(super) fn on_pick(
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

    pub(super) fn preview_add_opt(&self, kind: PickKind, index: &str) -> Option<Vec<String>> {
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
    pub(super) fn apply_pick(&mut self, kind: PickKind, index: &str, cx: &mut Context<Self>) {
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
    pub(super) fn apply_custom_pick(
        &mut self,
        kind: PickKind,
        index: &str,
        cx: &mut Context<Self>,
    ) {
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
}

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
