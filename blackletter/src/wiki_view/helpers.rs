//! The helpers slice of `WikiView` (see `wiki_view.rs` for the
//! module root). `use super::*` keeps the root's imports, actions,
//! and constants in scope; methods ride `pub(super)`.

use super::*;

impl WikiView {
    /// Cut to `max` chars with an ellipsis BEFORE layout: gpui's
    /// `truncate` lays out the whole string and then clips it, so an
    /// unclipped 200-char summary pays triple the text-layout cost of
    /// the ~70 chars the 430px column can actually show.
    pub(super) fn clip(s: &str, max: usize) -> String {
        if s.chars().count() <= max {
            return s.to_string();
        }
        let cut: String = s.chars().take(max).collect();
        format!("{}…", cut.trim_end())
    }

    pub(super) fn row_button(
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
pub(super) fn parse_rule_field(field: &str, value: &str) -> Result<RuleField, String> {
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
pub(super) fn pill(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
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
pub(super) fn split_body_spans(body: &str, clickable: impl Fn(&str) -> bool) -> Vec<Vec<BodySpan>> {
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
pub(super) fn cap_save(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(c) = out.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    out
}

/// The detail pane's tabular stat ledger: short key/value pairs from
/// the facet bag. Four columns max per row in the GUI; order is the
/// reading order (what you check first).
pub(super) fn stat_strip(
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

pub(super) fn toggle_str(v: &mut Vec<String>, s: &str) {
    match v.iter().position(|x| x == s) {
        Some(i) => {
            v.remove(i);
        }
        None => v.push(s.to_string()),
    }
}

pub(super) fn toggle_num<T: std::cmp::PartialEq + std::str::FromStr + Ord>(
    v: &mut Vec<T>,
    s: &str,
) {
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

pub(super) fn tri_of(t: Tri) -> Option<bool> {
    match t {
        Tri::Any => None,
        Tri::Yes => Some(true),
        Tri::No => Some(false),
    }
}

pub(super) fn tri_cycle(t: Tri, value: &str) -> Tri {
    let clicked = if value == "yes" { Tri::Yes } else { Tri::No };
    if t == clicked { Tri::Any } else { clicked }
}

pub(super) fn casting_bucket(value: &str) -> CastingBucket {
    match value {
        "action" => CastingBucket::Action,
        "bonus-action" => CastingBucket::BonusAction,
        "reaction" => CastingBucket::Reaction,
        _ => CastingBucket::Longer,
    }
}

pub(super) fn attack_of(value: &str) -> AttackFilter {
    match value {
        "attack" => AttackFilter::Attack,
        "save" => AttackFilter::Save,
        _ => AttackFilter::Neither,
    }
}

pub(super) fn range_of(value: &str) -> RangeBucket {
    match value {
        "touch" => RangeBucket::SelfTouch,
        "short" => RangeBucket::Short,
        _ => RangeBucket::Long,
    }
}

pub(super) fn duration_of(value: &str) -> DurationBucket {
    match value {
        "instant" => DurationBucket::Instant,
        "concentration" => DurationBucket::Concentration,
        _ => DurationBucket::Timed,
    }
}
