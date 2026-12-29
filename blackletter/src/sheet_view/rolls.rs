//! The rolls slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn open_roll_field(&mut self, kind: RollKind, cx: &mut Context<Self>) {
        let prompt = match kind {
            RollKind::Attack => "attack — [a]dv [d]is enter to roll",
            RollKind::Save => "save: str dex con int wis cha [a/d]",
            RollKind::Check => "check: skill name [a/d]",
            RollKind::Damage => "damage: e.g. 2d6+3 fire",
        };
        self.field = Some((FieldTarget::Roll(kind), Field::new("")));
        self.report(prompt, cx);
    }

    pub(super) fn on_tray_attack(
        &mut self,
        _: &TrayAttack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn on_tray_save(&mut self, _: &TraySave, _: &mut Window, cx: &mut Context<Self>) {
        self.open_roll_field(RollKind::Save, cx);
    }

    pub(super) fn on_tray_check(&mut self, _: &TrayCheck, _: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Purse {
            self.consolidate_purse(cx);
            cx.notify();
            return;
        }
        self.open_roll_field(RollKind::Check, cx);
    }

    pub(super) fn on_tray_damage(
        &mut self,
        _: &TrayDamage,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(super) fn take_advantage(tokens: &mut Vec<String>) -> Advantage {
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

    pub(super) fn log_roll(&mut self, line: String, cx: &mut Context<Self>) {
        // Chronological order; the bottom log auto-scrolls to the newest.
        self.roll_log.push(line.clone());
        if self.roll_log.len() > 50 {
            self.roll_log.remove(0);
        }
        self.log_scroll.scroll_to_bottom();
        self.report(line, cx);
    }

    pub(super) fn outcome_line(
        kind: &str,
        bonus: i64,
        out: &blackletter_types::RollOutcome,
    ) -> String {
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

    pub(super) fn commit_roll(&mut self, kind: RollKind, text: &str, cx: &mut Context<Self>) {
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
}
