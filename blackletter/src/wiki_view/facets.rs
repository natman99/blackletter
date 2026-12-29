//! The facets slice of `WikiView` (see `wiki_view.rs` for the
//! module root). `use super::*` keeps the root's imports, actions,
//! and constants in scope; methods ride `pub(super)`.

use super::*;

impl WikiView {
    pub(super) fn select_kind(&mut self, kind: WikiKind, cx: &mut Context<Self>) {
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
    pub(super) fn values_for(&self, group: Group) -> Vec<String> {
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
    pub(super) fn visible_groups(&self, has_sheet: bool) -> Vec<Group> {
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
    pub(super) fn active(&self, group: Group, value: &str) -> bool {
        let q = &self.filter.facets;
        match group {
            Group::Kinds => self.filter.kinds.iter().any(|k| k.label() == value),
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

    pub(super) fn toggle(&mut self, group: Group, value: &str, cx: &mut Context<Self>) {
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
                    Some((lo, hi)) if (lo - want).abs() < 0.01 || (hi - want).abs() < 0.01 => None,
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
            Group::Kinds => {
                // The strip's kind chip: × clears the gate (the rail
                // sets it).
                if self.filter.kinds.iter().any(|k| k.label() == value) {
                    self.filter.kinds.clear();
                }
            }
        }
        self.sel = 0;
        self.refilter(cx);
        self.sync_bar(cx);
        cx.notify();
    }

    /// Reprint the query strip from the AST (chips are the source of
    /// truth; the strip shows users the syntax their clicks produce).
    /// The unified strip IS the DSL mirror, so this writes the wiki's
    /// own field — unless the user is mid-edit in it, where reprinting
    /// would fight the caret.
    pub(super) fn sync_bar(&mut self, cx: &mut Context<Self>) {
        if self.insert {
            return;
        }
        let text = print_filter(&self.filter);
        if self.field.text() != text {
            self.field = Field::new(&text);
            self.field.caret_to_end();
        }
        let _ = cx;
    }

    pub(super) fn chip(
        group: Group,
        value: SharedString,
        active: bool,
        slot: usize,
    ) -> Stateful<Div> {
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
}
