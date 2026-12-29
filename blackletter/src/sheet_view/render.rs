//! The render slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn summary(&self) -> AnyElement {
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

    pub(super) fn center(&self, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn scrollable(&self, d: gpui::Div) -> gpui::Stateful<gpui::Div> {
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
    pub(super) fn section_frame(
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
    pub(super) fn expanded_before(&self) -> usize {
        match self.expanded {
            Some((s, i)) if s == self.section && i < self.sel => 1,
            _ => 0,
        }
    }

    /// Child index (within the scroll viewport's direct children) of the
    /// selected row, for ScrollHandle::scroll_to_item.
    pub(super) fn scroll_child(&self) -> usize {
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
    pub(super) fn scroll_sel_into_view(&self) {
        self.scroll.scroll_to_item(self.scroll_child());
    }

    pub(super) fn basic_section(&self, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn row(&self, i: usize, text: String, cx: &mut Context<Self>) -> AnyElement {
        self.row_gutter(i, None, text, Vec::new(), cx)
    }

    /// List row with the unified 28px status gutter
    /// (design-language.md §5, catch-point 2): the marker — proficiency
    /// ◆/◇, cast-mode letter, active dot — centers inside the gutter so
    /// every row title in every section sits on the same vertical rail.
    pub(super) fn row_gutter(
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
    pub(super) fn pill(text: String, color: gpui::Hsla) -> AnyElement {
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
    pub(super) fn drawer(id: (&'static str, usize), text: String) -> AnyElement {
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
    pub(super) fn group_header(label: &'static str) -> AnyElement {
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

    pub(super) fn action_row(&self, i: usize, label: String, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn row_pips(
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

    pub(super) fn notes_section(&self, _cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn tray(&self, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn combat_section(&self, cx: &mut Context<Self>) -> AnyElement {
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
