//! The pickers slice of `MonsterWorkshopView` (root: the file of
//! the same name). `use super::*` keeps the root's imports and
//! types in scope; methods ride `pub(super)`.

use super::*;

impl MonsterWorkshopView {
    pub(super) fn show_picker(
        &mut self,
        picker: Entity<Picker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = Some(picker.clone());
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.say("type to filter · j/k move · enter picks · esc closes", cx);
        cx.notify();
    }

    /// Focus the view *before* the closing picker entity is released
    /// (the wizard's picker-close finding: gpui clears window focus
    /// when the focused entity is dropped, and the drop lands after
    /// the update frame).
    pub(super) fn on_picker_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.picker = None;
        // The picker's hint line belongs to the picker: once it is
        // gone, the status line goes back to empty (the hotkey
        // contract lives in the bottom tray, not up here).
        self.status = SharedString::default();
        cx.notify();
    }

    pub(super) fn add_trait_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String, String)> =
            blackletter_types::workshop::from_srd::known_traits()
                .into_iter()
                .map(|(name, desc, effects)| {
                    (
                        name.to_string(),
                        name.to_string(),
                        format!(
                            "{desc}  [{}]",
                            effects
                                .iter()
                                .map(effect_pill)
                                .collect::<Vec<_>>()
                                .join(" ")
                        ),
                    )
                })
                .collect();
        let view = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Trait,
                rows,
                move |outcome, window, cx| match outcome {
                    PickerOutcome::Chosen(name) => {
                        view.update(cx, |v, cx| v.apply_trait_choice(&name, cx))
                            .ok();
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                    PickerOutcome::Cancelled => {
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    pub(super) fn apply_trait_choice(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some((_, _, effects)) = blackletter_types::workshop::from_srd::known_traits()
            .into_iter()
            .find(|(n, _, _)| *n == name)
        {
            self.spec.traits.push(MonsterTrait {
                name: name.to_string(),
                desc: String::new(),
                effects,
            });
            self.dirty = true;
            self.say(format!("added trait {name}"), cx);
            self.reevaluate(cx);
        }
    }

    pub(super) fn skill_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String, String)> = SKILLS
            .iter()
            .map(|sk| {
                (
                    sk.to_string(),
                    sk.to_string(),
                    format!("+{} at the current scores", skill_bonus(&self.spec, sk)),
                )
            })
            .collect();
        let view = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Feature,
                rows,
                move |outcome, window, cx| match outcome {
                    PickerOutcome::Chosen(name) => {
                        view.update(cx, |v, cx| v.apply_skill_choice(&name, cx))
                            .ok();
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                    PickerOutcome::Cancelled => {
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    pub(super) fn apply_skill_choice(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = skill_title(name);
        if !self.spec.defenses.skill_proficiencies.contains(&name) {
            self.spec.defenses.skill_proficiencies.push(name.clone());
            self.dirty = true;
            self.say(format!("added skill proficiency {name}"), cx);
            self.reevaluate(cx);
        }
    }

    pub(super) fn add_action(&mut self, cx: &mut Context<Self>) {
        self.spec.actions.push(MonsterAction {
            name: "New Attack".into(),
            kind: ActionKind::MeleeAttack,
            to_hit: Some(3),
            save: None,
            damage: "1d8+2".parse().ok(),
            damage_type: Some(DamageType::Slashing),
            recharge: None,
            targets_assumed: 1.0,
            rider: None,
            components: Vec::new(),
        });
        self.dirty = true;
        self.reevaluate(cx);
    }

    pub(super) fn clone_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<(String, String, String)> = self
            .corpus
            .monsters
            .iter()
            .map(|m| {
                (
                    m.index.clone(),
                    m.name.clone(),
                    format!(
                        "CR {} · {} hp · AC {}",
                        fmt_cr(m.challenge_rating as f32),
                        m.hit_points,
                        m.armor_class.iter().map(|a| a.value).max().unwrap_or(10)
                    ),
                )
            })
            .collect();
        let view = cx.entity().downgrade();
        let picker = cx.new(|cx| {
            Picker::with_rows(
                PickKind::Character,
                rows,
                move |outcome, window, cx| match outcome {
                    PickerOutcome::Chosen(index) => {
                        view.update(cx, |v, cx| v.apply_clone(&index, cx)).ok();
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                    PickerOutcome::Cancelled => {
                        view.update(cx, |v, cx| v.on_picker_done(window, cx)).ok();
                    }
                },
                cx,
            )
        });
        self.show_picker(picker, window, cx);
    }

    pub(super) fn apply_clone(&mut self, index: &str, cx: &mut Context<Self>) {
        if let Some(m) = self.corpus.monster(index) {
            let spec = spec_from_monster(m);
            self.say(format!("cloned {} from the SRD", spec.name), cx);
            self.load_spec(spec, cx);
        }
    }

    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.campaign_root.clone() else {
            self.say("no campaign open — export needs a campaign folder", cx);
            return;
        };
        let dir = crate::session::campaign_corpus_dir(&root);
        let path = dir.join("5e-SRD-Monsters.json");
        let row = workshop_export_row(&self.spec);
        let result = (|| -> anyhow::Result<()> {
            std::fs::create_dir_all(&dir)?;
            let mut rows: Vec<serde_json::Value> = match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e.into()),
            };
            let index = row["index"].as_str().unwrap_or("").to_string();
            rows.retain(|r| r.get("index").and_then(|i| i.as_str()) != Some(&index));
            rows.push(row);
            rows.sort_by_key(|r| {
                r.get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string()
            });
            std::fs::write(&path, serde_json::to_string_pretty(&rows)?)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                // An exported block is no longer pending.
                self.drafts.retain(|d| d.index != self.spec.index);
                save_drafts(&self.drafts, &self.drafts_path);
                self.say(
                    format!("exported {} to {}", self.spec.name, path.display()),
                    cx,
                )
            }
            Err(e) => self.say(format!("export failed: {e}"), cx),
        }
    }
}
