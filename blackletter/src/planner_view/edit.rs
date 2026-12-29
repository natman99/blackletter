//! The edit slice of `PlannerView` (root: `planner_view.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl PlannerView {
    pub(super) fn say(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }

    pub(super) fn fork(&mut self, cx: &mut Context<Self>) {
        let Some(spec) = self.spec.clone() else {
            self.say("nothing to fork — no spec loaded", cx);
            return;
        };
        self.branch = Some(spec);
        self.branch_gen += 1;
        self.branch_char = None;
        self.deltas.clear();
        self.say(
            "branch forked — +/- level, j/k cursor, a/t/s edit, r re-executes",
            cx,
        );
    }

    pub(super) fn discard(&mut self, cx: &mut Context<Self>) {
        self.compute = None; // cancels any in-flight build
        self.branch_gen += 1;
        self.busy = false;
        self.branch = None;
        self.branch_char = None;
        self.deltas.clear();
        self.say("branch discarded", cx);
    }

    /// Nudge the branch's total level. `+` grows the class entry under
    /// the rail cursor (entry 0 by default); `-` peels character levels
    /// off the END of the progression, exactly mirroring how the
    /// executor sequences them. For stacks with an explicit
    /// `progression.level_order` the order list is grown/shrunk in
    /// lockstep — a stale order list is the invalid-branch bug the
    /// scaffold used to produce (live check 2026-12-11). ASI levels and
    /// spell growth are auto-filled deterministically by `autofill` so
    /// the spec stays VALID against the Levels rows; the user edits the
    /// details through the diff, not by fighting validation.
    pub(super) fn bump_level(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some(branch) = self.branch.clone() else {
            self.say("f forks a branch first", cx);
            return;
        };
        let total: i64 = branch.classes.iter().map(|e| e.levels).sum();
        let next = total + delta;
        if !(1..=20).contains(&next) {
            self.say("branch level stays within 1..=20", cx);
            return;
        }
        let mut branch = branch;
        if delta > 0 {
            // The rail cursor names the gaining entry when it sits on
            // one of that entry's rows; otherwise entry 0 (the
            // single-class scaffold default).
            let pos = self
                .cursor_class()
                .map_or(0, |(pos, _)| pos.min(branch.classes.len() - 1));
            branch.classes[pos].levels += delta;
            if let Some(order) = branch.progression.level_order.as_mut() {
                order.push(branch.classes[pos].class.clone());
            }
        } else if let Some(order) = branch.progression.level_order.clone() {
            // Peel the last entered levels off the order; an entry
            // entering at class level 1 costs a level with no order
            // entry of its own (its class entry disappears at 0).
            let mut remaining = usize::try_from(-delta).unwrap_or(1);
            let mut levels: Vec<i64> = branch.classes.iter().map(|e| e.levels).collect();
            let mut order = order;
            while remaining > 0 {
                if let Some(name) = order.pop() {
                    if let Some(p) = branch
                        .classes
                        .iter()
                        .position(|c| c.class.eq_ignore_ascii_case(&name))
                    {
                        levels[p] -= 1;
                    }
                } else {
                    match levels.iter().rposition(|&l| l > 0) {
                        Some(p) => levels[p] -= 1,
                        None => break,
                    }
                }
                remaining -= 1;
            }
            for (e, l) in branch.classes.iter_mut().zip(levels) {
                e.levels = l;
            }
            branch.classes.retain(|e| e.levels > 0);
            branch.progression.level_order = Some(order);
        } else {
            for e in branch.classes.iter_mut().rev() {
                let take = e.levels.min(-delta);
                e.levels -= take;
                if take >= -delta {
                    break;
                }
            }
            branch.classes.retain(|e| e.levels > 0);
        }
        self.autofill(&mut branch);
        self.branch = Some(branch);
        self.branch_gen += 1;
        self.branch_char = None; // stale result must not diff against a new spec
        self.say(format!("branch level {next} — r re-executes"), cx);
    }

    /// Fill what validation demands, per CLASS ENTRY (multiclass-aware):
    /// ASI entries at the character levels where the sequence enters a
    /// class whose row grants one (+2 to the highest base,
    /// deterministic); subclass picks only from options whose archetype
    /// level is reached AND whose race prerequisite the spec's race
    /// satisfies (the old first-subclass-always pick handed the
    /// custom-lineage hexvoker an elf-only bladesinging); spell and
    /// Mystic Arcanum top-ups from each entry's own class list,
    /// inserted at the entry's POSITIONAL slice offset (picks are
    /// positional across the stack — appending broke a warlock entry
    /// whose slice sits after the wizard's).
    pub(super) fn autofill(&mut self, branch: &mut BuildSpec) {
        // Walk the level sequence (levels 2..=total) tracking each
        // entry's running class level.
        let order: Vec<usize> = match &branch.progression.level_order {
            Some(names) => names
                .iter()
                .filter_map(|n| {
                    branch
                        .classes
                        .iter()
                        .position(|c| c.class.eq_ignore_ascii_case(n))
                })
                .collect(),
            None => (0..branch.classes.len())
                .flat_map(|p| {
                    let n = branch.classes[p].levels - if p == 0 { 1 } else { 0 };
                    vec![p; n.max(0) as usize]
                })
                .collect(),
        };
        // Mirror validate_spec's walk EXACTLY (validate.rs:427-471):
        // each entry starts at class level 0, its first occurrence in
        // the sequence is the class-entry level (grants no ASI), and
        // every later occurrence plans from the level the entry is AT.
        // Seeding this with each entry's TOTAL levels (the old code)
        // computed ASI levels from class levels like 17..20, so peeling
        // a multiclass spec left real ASI levels unbacked ("level 18
        // grants an ASI — the spec must give feat or asi for it").
        let mut cur: Vec<i64> = vec![0; branch.classes.len()];
        if let Some(first) = cur.first_mut() {
            // Entry 0's class-entry level is character level 1, which
            // the sequence list omits by convention.
            *first = 1;
        }
        let mut asi_char_levels: Vec<i64> = Vec::new();
        for (k, &pos) in order.iter().enumerate() {
            let char_level = k as i64 + 2;
            if cur[pos] == 0 {
                cur[pos] = 1; // a later entry's class-entry level
                continue;
            }
            let cl = cur[pos];
            cur[pos] += 1;
            if let Some(ct) = branch.classes[pos].class.parse().ok()
                && let Some(plan) =
                    blackletter_types::sheet::levelup::plan_level_up(&self.corpus, &ct, cl, None, 0)
                && plan.asi_points > 0
            {
                asi_char_levels.push(char_level);
            }
        }
        // Keep entries at ASI levels plus features-only entries (named
        // picks ride those); drop feat/ASI entries the new sequence no
        // longer grants.
        branch.progression.levels.retain(|lc| {
            asi_char_levels.contains(&lc.level) || (lc.feat.is_none() && lc.asi.is_empty())
        });
        // Cap headroom rides on base + RACIAL bumps + ASI already
        // allocated, and must persist ACROSS ASI levels: recomputing
        // from the spec's base scores each time handed the same INT +2
        // at 4, 8 and 12 (elf INT 16 -> 22 at level 12). Allocation is
        // deterministic: +2 to the highest score below 20, spilling to
        // the next when that would breach the cap (2014 ASI = +2 or
        // +1/+1).
        let mut running: BTreeMap<String, i64> = branch.scores.clone();
        let bump = |rows: &[blackletter_types::database::race::Race],
                    want: &str,
                    running: &mut BTreeMap<String, i64>| {
            if let Some(r) = rows.iter().find(|r| {
                r.index == want || blackletter_types::database::grants::name_eq(&r.name, want)
            }) {
                for ab in &r.ability_bonuses {
                    *running.entry(ab.ability_score.index.clone()).or_default() += ab.bonus;
                }
            }
        };
        bump(&self.corpus.races, &branch.race, &mut running);
        if let Some(want) = branch.subrace.clone()
            && let Some(s) = self.corpus.subraces.iter().find(|s| {
                s.index == want
                    || blackletter_types::database::grants::name_eq(&s.name, want.as_str())
            })
        {
            for ab in &s.ability_bonuses {
                *running.entry(ab.ability_score.index.clone()).or_default() += ab.bonus;
            }
        }
        for lc in branch.progression.levels.iter() {
            for (k, v) in &lc.asi {
                *running.entry(k.clone()).or_default() += v;
            }
        }
        for l in asi_char_levels {
            if branch.progression.levels.iter().any(|lc| lc.level == l) {
                continue;
            }
            let mut slots: Vec<(String, i64)> = running.clone().into_iter().collect();
            slots.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let mut points = 2i64;
            let mut asi: BTreeMap<String, i64> = BTreeMap::new();
            for (k, v) in slots {
                if points == 0 {
                    break;
                }
                if v >= 20 {
                    continue;
                }
                let give = points.min(20 - v).min(2);
                *running.entry(k.clone()).or_default() += give;
                asi.insert(k, give);
                points -= give;
            }
            branch
                .progression
                .levels
                .push(blackletter_types::build::LevelChoice {
                    level: l,
                    asi,
                    ..Default::default()
                });
        }
        branch.progression.levels.sort_by_key(|lc| lc.level);
        // Subclass: only options whose archetype level is reached and
        // whose race prerequisite the spec's race satisfies.
        let race = branch.race.clone();
        let subrace = branch.subrace.clone();
        for entry in &mut branch.classes {
            if entry.subclass.is_some() {
                continue;
            }
            let Some(class) = self.corpus.class(&entry.class) else {
                continue;
            };
            let reached = |s: &&blackletter_types::database::reference::Reference| {
                subclass_archetype_level(&self.corpus, &s.index).is_some_and(|a| entry.levels >= a)
            };
            let eligible = |s: &&blackletter_types::database::reference::Reference| {
                race_prereq_ok(&self.corpus, &s.index, &race, subrace.as_deref())
            };
            // Prefer a prerequisite-clean option; if every reached
            // option is gated out, take the first reached one anyway so
            // the validator NAMES the violation on `r` rather than
            // silently leaving the archetype unpicked.
            let pick = class
                .subclasses
                .iter()
                .find(|s| reached(s) && eligible(s))
                .or_else(|| class.subclasses.iter().find(|s| reached(s)))
                .map(|s| s.index.clone());
            if pick.is_some() {
                entry.subclass = pick;
            }
        }
        // Spell growth: per-entry expectations from that entry's Levels
        // rows, topped up from that entry's class list at the entry's
        // positional offset.
        let mut c_off = 0usize;
        let mut k_off = 0usize;
        for entry in branch.classes.clone() {
            let expect = |spell_level: i64| -> usize {
                corpus_spell_count(&self.corpus, &entry.class, entry.levels, spell_level)
            };
            let want_c = expect(0);
            let list = self.corpus.class_spell_list(&entry.class, 0);
            spell_fit(&mut branch.spells.cantrips, c_off, c_off + want_c, &list);
            c_off += want_c;
            let full_list = matches!(entry.class.as_str(), "cleric" | "druid");
            if !full_list {
                let want_k = spell_expect(&self.corpus, &entry.class, entry.levels);
                let mut list = self.corpus.class_spell_list_with_expanded(
                    &entry.class,
                    entry.subclass.as_deref(),
                    1,
                );
                // The expectation is a TOTAL across the stack, and the
                // validator's membership check accepts any castable
                // level — a level-12 wizard needs 28 known but the SRD
                // level-1 wizard list is shorter than that, so widen
                // the pool instead of leaving the branch a pick short.
                let mut lvl = 2;
                while list.len() < want_k && lvl <= 9 {
                    list.extend(self.corpus.class_spell_list_with_expanded(
                        &entry.class,
                        entry.subclass.as_deref(),
                        lvl,
                    ));
                    lvl += 1;
                }
                spell_fit(&mut branch.spells.known, k_off, k_off + want_k, &list);
                k_off += want_k;
            }
        }
        // Mystic Arcanum: warlock levels 17..20 grant one pick each at
        // spell levels 6..9.
        if let Some(war) = branch
            .classes
            .iter()
            .find(|e| e.class.eq_ignore_ascii_case("warlock"))
        {
            let want = match war.levels {
                l if l >= 17 => 4,
                l if l >= 15 => 3,
                l if l >= 13 => 2,
                l if l >= 11 => 1,
                _ => 0,
            };
            if branch.spells.mystic_arcanum.len() < want {
                for sl in 6..=9 {
                    if branch.spells.mystic_arcanum.len() >= want {
                        break;
                    }
                    let list = self.corpus.class_spell_list_with_expanded(
                        "warlock",
                        war.subclass.as_deref(),
                        sl,
                    );
                    let off = branch.spells.mystic_arcanum.len();
                    spell_top_up(&mut branch.spells.mystic_arcanum, off, off + 1, &list);
                }
            }
        }
    }
}
