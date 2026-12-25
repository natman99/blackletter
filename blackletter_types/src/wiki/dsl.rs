//! The textual mirror of `WikiFilter`: `kind:spell class:wizard
//! level:<=3 conc:no "fire ball"`. The GUI never *requires* this —
//! chips mutate the AST directly — but the DSL bar prints the current
//! filter from the AST, so users can read the syntax they're already
//! using without learning it first. Parse and print are exact inverses
//! (round-trip tested).

use super::{
    entry::WikiKind,
    facets::{AttackFilter, CastingBucket, DurationBucket, RangeBucket, Tri},
    filter::WikiFilter,
    lens::Lens,
};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("wiki filter: {message}")]
pub struct DslError {
    pub message: String,
}

impl DslError {
    fn new(msg: impl Into<String>) -> Self {
        DslError {
            message: msg.into(),
        }
    }
}

/// Split on whitespace, honoring double-quoted spans.
fn tokenize(s: &str) -> Result<Vec<String>, DslError> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut had = false;
    for ch in s.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                had = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => {
                cur.push(c);
                had = false;
                let _ = had;
            }
        }
    }
    if in_quotes {
        return Err(DslError::new("unbalanced quote"));
    }
    if !cur.is_empty() || had {
        out.push(cur);
    }
    Ok(out)
}

fn lower(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

/// Parse a `key:value` token into the AST.
pub fn parse_dsl(s: &str) -> Result<WikiFilter, DslError> {
    let mut f = WikiFilter::default();
    for tok in tokenize(s)? {
        let Some((key, val)) = tok.split_once(':') else {
            let t = lower(&tok);
            if !t.is_empty() {
                f.text.push(t);
            }
            continue;
        };
        // Sheet lenses live on the filter itself, not the facet query;
        // handled before the facets borrow. `me` and `yes` are the
        // same switch (the GUI prints `owned:yes` / `eligible:me`).
        match lower(key).as_str() {
            "owned" | "eligible" => {
                let on = matches!(lower(val).as_str(), "yes" | "me" | "true" | "1");
                let off = matches!(lower(val).as_str(), "no" | "false" | "0");
                if !on && !off {
                    return Err(DslError::new(format!(
                        "`{key}` takes yes/me or no; got `{val}`"
                    )));
                }
                f.lens = if on {
                    Some(if key.eq_ignore_ascii_case("owned") {
                        Lens::Owned
                    } else {
                        Lens::Eligible
                    })
                } else {
                    None
                };
                continue;
            }
            _ => {}
        }
        let q = &mut f.facets;
        match lower(key).as_str() {
            "kind" => {
                let k = WikiKind::from_key(val)
                    .ok_or_else(|| DslError::new(format!("unknown kind `{val}`")))?;
                if !f.kinds.contains(&k) {
                    f.kinds.push(k);
                }
            }
            "visibility" | "vis" => {
                // `visibility:public` = the Player Window stance (hide
                // DM-only rows); `visibility:dm` = show DM-only too.
                f.max_visibility = match lower(val).as_str() {
                    "public" => Some(super::entry::Visibility::Public),
                    "dm" | "dm-only" | "all" => None,
                    v => {
                        return Err(DslError::new(format!(
                            "`{v}` is not a visibility (public, dm)"
                        )));
                    }
                };
            }
            "level" => {
                let (lo, hi) = parse_range(val)?;
                for l in lo..=hi {
                    if !q.levels.contains(&l) {
                        q.levels.push(l);
                    }
                }
            }
            "school" => push_unique(&mut q.schools, lower(val)),
            "class" => push_unique(&mut q.classes, lower(val)),
            "conc" | "concentration" => q.concentration = parse_tri(key, val)?,
            "ritual" => q.ritual = parse_tri(key, val)?,
            "cast" | "casting" => {
                q.casting = match lower(val).replace(['-', ' '], "_").as_str() {
                    "action" | "1_action" => CastingBucket::Action,
                    "bonus_action" | "1_bonus_action" => CastingBucket::BonusAction,
                    "reaction" | "1_reaction" => CastingBucket::Reaction,
                    "longer" => CastingBucket::Longer,
                    v => {
                        return Err(DslError::new(format!(
                            "`{v}` is not a casting time (action, bonus-action, reaction, longer)"
                        )));
                    }
                };
            }
            "comp" | "component" | "components" => {
                let v = lower(val);
                if !matches!(v.as_str(), "v" | "s" | "m") {
                    return Err(DslError::new(format!("component `{val}` is v, s, or m")));
                }
                push_unique(&mut q.components, v);
            }
            "dmg" | "damage" => push_unique(&mut q.damage_types, lower(val)),
            "dc" | "save" | "saves" => push_unique(&mut q.saves, lower(val)),
            "attack" => {
                q.attack = match lower(val).as_str() {
                    "attack" => AttackFilter::Attack,
                    "save" => AttackFilter::Save,
                    "neither" => AttackFilter::Neither,
                    v => return Err(DslError::new(format!("`{v}` is not attack/save/neither"))),
                };
            }
            "range" => {
                q.range = match lower(val).as_str() {
                    "self" | "touch" => RangeBucket::SelfTouch,
                    "short" => RangeBucket::Short,
                    "long" => RangeBucket::Long,
                    v => return Err(DslError::new(format!("`{v}` is not self/touch/short/long"))),
                };
            }
            "duration" | "dur" => {
                q.duration = match lower(val).as_str() {
                    "instant" | "instantaneous" => DurationBucket::Instant,
                    "concentration" => DurationBucket::Concentration,
                    "timed" => DurationBucket::Timed,
                    v => {
                        return Err(DslError::new(format!(
                            "`{v}` is not instant/concentration/timed"
                        )));
                    }
                };
            }
            "prereq" => {
                let v = lower(val);
                if v == "none" {
                    q.prereq_none = true;
                } else {
                    let (ability, min) = split_ability_min(&v)?;
                    push_prereq(&mut q.prereq_abilities, ability, min);
                }
            }
            "category" => push_unique(&mut q.categories, lower(val)),
            "weapon" => push_unique(&mut q.weapon_categories, lower(val)),
            "wrange" => push_unique(&mut q.weapon_ranges, lower(val)),
            "armor" => push_unique(&mut q.armor_categories, lower(val)),
            "property" => push_unique(&mut q.properties, lower(val)),
            "cost" => q.max_cost_cp = Some(parse_cost_cp(val)?),
            "weight" => q.max_weight_lb = Some(parse_max(val)?),
            "ac" => q.min_ac = Some(parse_min(val)?),
            "rarity" => push_unique(&mut q.rarities, lower(val)),
            "attunement" | "attune" => q.attunement = parse_tri(key, val)?,
            "size" => push_unique(&mut q.sizes, lower(val)),
            "speed" => q.min_speed = Some(parse_min(val)?),
            "cr" => q.cr = Some(parse_cr_range(val)?),
            "type" => push_unique(&mut q.creature_types, lower(val)),
            "die" | "hitdie" => {
                let lv = lower(val);
                let v = lv.trim_start_matches('d');
                let n: i64 = v
                    .parse()
                    .map_err(|_| DslError::new(format!("hit die `{val}` is not a number")))?;
                if !q.hit_dice.contains(&n) {
                    q.hit_dice.push(n);
                }
            }
            other => {
                return Err(DslError::new(format!(
                    "unknown filter `{other}:` (try kind:, level:, class:, school:, cast:, \
                     conc:, ritual:, comp:, dmg:, dc:, attack:, range:, duration:, prereq:, \
                     category:, weapon:, wrange:, armor:, property:, cost:, weight:, ac:, \
                     rarity:, attunement:, size:, speed:, die:, cr:, type:)"
                )));
            }
        }
    }
    Ok(f)
}

/// Print the AST back to canonical DSL text (the DSL bar's mirror).
#[must_use]
pub fn print_filter(f: &WikiFilter) -> String {
    let mut parts: Vec<String> = Vec::new();
    for k in &f.kinds {
        parts.push(format!("kind:{}", k.label()));
    }
    if let Some(lens) = f.lens {
        parts.push(
            match lens {
                Lens::Owned => "owned:yes",
                Lens::Eligible => "eligible:me",
            }
            .to_string(),
        );
    }
    if let Some(vis) = f.max_visibility {
        // Only the Player Window stance prints; `None` (see-everything)
        // is the default and stays silent.
        if vis == super::entry::Visibility::Public {
            parts.push("visibility:public".to_string());
        }
    }
    let q = &f.facets;
    for l in &q.levels {
        parts.push(format!("level:{l}"));
    }
    for s in &q.schools {
        parts.push(format!("school:{s}"));
    }
    for c in &q.classes {
        parts.push(format!("class:{c}"));
    }
    for (key, tri) in [
        ("conc", q.concentration),
        ("ritual", q.ritual),
        ("attunement", q.attunement),
    ] {
        if tri != Tri::Any {
            parts.push(format!(
                "{key}:{}",
                match tri {
                    Tri::Yes => "yes",
                    Tri::No => "no",
                    Tri::Any => "any",
                }
            ));
        }
    }
    if q.casting != CastingBucket::Any {
        parts.push(format!(
            "cast:{}",
            match q.casting {
                CastingBucket::Action => "action",
                CastingBucket::BonusAction => "bonus-action",
                CastingBucket::Reaction => "reaction",
                CastingBucket::Longer => "longer",
                CastingBucket::Any => unreachable!(),
            }
        ));
    }
    for c in &q.components {
        parts.push(format!("comp:{c}"));
    }
    for d in &q.damage_types {
        parts.push(format!("dmg:{d}"));
    }
    for d in &q.saves {
        parts.push(format!("dc:{d}"));
    }
    if q.attack != AttackFilter::Any {
        parts.push(format!(
            "attack:{}",
            match q.attack {
                AttackFilter::Attack => "attack",
                AttackFilter::Save => "save",
                AttackFilter::Neither => "neither",
                AttackFilter::Any => unreachable!(),
            }
        ));
    }
    if q.range != RangeBucket::Any {
        parts.push(format!(
            "range:{}",
            match q.range {
                RangeBucket::SelfTouch => "touch",
                RangeBucket::Short => "short",
                RangeBucket::Long => "long",
                RangeBucket::Any => unreachable!(),
            }
        ));
    }
    if q.duration != DurationBucket::Any {
        parts.push(format!(
            "duration:{}",
            match q.duration {
                DurationBucket::Instant => "instant",
                DurationBucket::Concentration => "concentration",
                DurationBucket::Timed => "timed",
                DurationBucket::Any => unreachable!(),
            }
        ));
    }
    if q.prereq_none {
        parts.push("prereq:none".into());
    }
    for (a, m) in &q.prereq_abilities {
        parts.push(if *m == 0 {
            format!("prereq:{a}")
        } else {
            format!("prereq:{a}{m}")
        });
    }
    for c in &q.categories {
        parts.push(format!("category:{c}"));
    }
    for c in &q.weapon_categories {
        parts.push(format!("weapon:{c}"));
    }
    for c in &q.weapon_ranges {
        parts.push(format!("wrange:{c}"));
    }
    for c in &q.armor_categories {
        parts.push(format!("armor:{c}"));
    }
    for p in &q.properties {
        parts.push(format!("property:{p}"));
    }
    if let Some(c) = q.max_cost_cp {
        // Mirror in gp when it divides evenly (the common case);
        // otherwise show the exact copper bound.
        if c % 100 == 0 {
            parts.push(format!("cost:<={}", c / 100));
        } else {
            parts.push(format!("cost:<={c}cp"));
        }
    }
    if let Some(w) = q.max_weight_lb {
        parts.push(format!("weight:<={}", trim_num(w)));
    }
    if let Some(a) = q.min_ac {
        parts.push(format!("ac:>={a}"));
    }
    for r in &q.rarities {
        parts.push(format!("rarity:{r}"));
    }
    for s in &q.sizes {
        parts.push(format!("size:{s}"));
    }
    if let Some(s) = q.min_speed {
        parts.push(format!("speed:>={s}"));
    }
    for d in &q.hit_dice {
        parts.push(format!("die:{d}"));
    }
    if let Some((lo, hi)) = q.cr {
        let lo_s = super::facets::cr_label(lo);
        let hi_s = super::facets::cr_label(hi);
        if lo_s == hi_s {
            parts.push(format!("cr:{lo_s}"));
        } else if lo == 0.0 {
            parts.push(format!("cr:<={hi_s}"));
        } else if hi == 30.0 {
            parts.push(format!("cr:>={lo_s}"));
        } else {
            parts.push(format!("cr:{lo_s}..{hi_s}"));
        }
    }
    for t in &q.creature_types {
        parts.push(format!("type:{t}"));
    }
    for t in &f.text {
        parts.push(if t.contains(' ') {
            format!("\"{t}\"")
        } else {
            t.clone()
        });
    }
    parts.join(" ")
}

fn trim_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !s.is_empty() && !v.contains(&s) {
        v.push(s);
    }
}

fn push_prereq(v: &mut Vec<(String, i32)>, ability: String, min: i32) {
    if let Some(slot) = v.iter_mut().find(|(a, _)| *a == ability) {
        slot.1 = slot.1.max(min);
    } else {
        v.push((ability, min));
    }
}

fn parse_tri(key: &str, val: &str) -> Result<Tri, DslError> {
    Tri::parse(val).ok_or_else(|| DslError::new(format!("`{key}:` takes yes, no, or any")))
}

/// `3`, `<=3`, `>=3`, `1..3` → inclusive (lo, hi).
fn parse_range(val: &str) -> Result<(u8, u8), DslError> {
    let v = val.trim();
    if let Some(r) = v.strip_prefix("<=") {
        return Ok((
            0,
            r.trim()
                .parse()
                .map_err(|_| DslError::new(format!("bad level `{val}`")))?,
        ));
    }
    if let Some(r) = v.strip_prefix(">=") {
        return Ok((
            r.trim()
                .parse()
                .map_err(|_| DslError::new(format!("bad level `{val}`")))?,
            9,
        ));
    }
    if let Some((a, b)) = v.split_once("..") {
        return Ok((
            a.trim()
                .parse()
                .map_err(|_| DslError::new(format!("bad level `{val}`")))?,
            b.trim()
                .parse()
                .map_err(|_| DslError::new(format!("bad level `{val}`")))?,
        ));
    }
    let n: u8 = v
        .parse()
        .map_err(|_| DslError::new(format!("bad level `{val}`")))?;
    Ok((n, n))
}

/// CR range: `3`, `<=1/2`, `>=10`, `1..3`, `1/4..2`. Fractions are
/// the book's own (`1/8`, `1/4`, `1/3`, `1/2`, `3/4`); `>=` tops out
/// at the highest printed CR (30).
fn parse_cr_range(val: &str) -> Result<(f64, f64), DslError> {
    let bad = || DslError::new(format!("bad cr `{val}` (try 3, 1/2, <=1/2, >=10, 1..3)"));
    let v = val.trim();
    if let Some(r) = v.strip_prefix("<=") {
        return Ok((0.0, super::facets::parse_cr(r.trim()).ok_or_else(bad)?));
    }
    if let Some(r) = v.strip_prefix(">=") {
        return Ok((super::facets::parse_cr(r.trim()).ok_or_else(bad)?, 30.0));
    }
    if let Some((a, b)) = v.split_once("..") {
        return Ok((
            super::facets::parse_cr(a.trim()).ok_or_else(bad)?,
            super::facets::parse_cr(b.trim()).ok_or_else(bad)?,
        ));
    }
    let n = super::facets::parse_cr(v).ok_or_else(bad)?;
    Ok((n, n))
}

/// `cost:<=25` (gp, the default unit), `cost:<=50sp`, `cost:<=500cp`,
/// `cost:<=2pp` — parsed to exact copper. Bare numbers stay gp for
/// backwards compatibility with existing queries.json saved queries.
fn parse_cost_cp(val: &str) -> Result<i64, DslError> {
    // strip_prefix, NOT trim_start_matches: the latter treats "<=" as
    // a char set and eats leading digits ("<=50sp" -> "0sp").
    let v = val.trim().strip_prefix("<=").unwrap_or(val.trim()).trim();
    let (num, rate) = if let Some(n) = v.strip_suffix("pp") {
        (n, 1000)
    } else if let Some(n) = v.strip_suffix("gp") {
        (n, 100)
    } else if let Some(n) = v.strip_suffix("ep") {
        (n, 50)
    } else if let Some(n) = v.strip_suffix("sp") {
        (n, 10)
    } else if let Some(n) = v.strip_suffix("cp") {
        (n, 1)
    } else {
        (v, 100)
    };
    let n: f64 = num
        .trim()
        .parse()
        .map_err(|_| DslError::new(format!("`{val}` is not a cost (e.g. 25, 25gp, 250sp)")))?;
    let cp10 = (n * 10.0).round() as i64 * rate;
    if cp10 % 10 != 0 || cp10 < 0 {
        return Err(DslError::new(format!("`{val}` is not a whole-coin cost")));
    }
    Ok(cp10 / 10)
}

fn parse_max(val: &str) -> Result<f64, DslError> {
    let v = val.trim().trim_start_matches("<=").trim();
    v.parse()
        .map_err(|_| DslError::new(format!("`{val}` is not a number")))
}

fn parse_min(val: &str) -> Result<i64, DslError> {
    let v = val.trim().trim_start_matches(">=").trim();
    v.parse()
        .map_err(|_| DslError::new(format!("`{val}` is not a number")))
}

/// `str13` → ("str", 13); `str` → ("str", 0).
fn split_ability_min(v: &str) -> Result<(String, i32), DslError> {
    let split = v.find(|c: char| c.is_ascii_digit()).unwrap_or(v.len());
    let (a, m) = v.split_at(split);
    if a.is_empty() {
        return Err(DslError::new(format!(
            "prereq `{v}` needs an ability (str, dex, con, int, wis, cha)"
        )));
    }
    let min: i32 = if m.is_empty() {
        0
    } else {
        m.parse()
            .map_err(|_| DslError::new(format!("prereq `{v}` has a bad score")))?
    };
    Ok((a.to_string(), min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_reference_query() {
        let f = parse_dsl("kind:spell class:wizard level:<=3 conc:no \"fire ball\"").unwrap();
        assert_eq!(f.kinds, vec![WikiKind::Spell]);
        assert_eq!(f.facets.classes, vec!["wizard"]);
        assert_eq!(f.facets.levels, vec![0, 1, 2, 3]);
        assert_eq!(f.facets.concentration, Tri::No);
        assert_eq!(f.text, vec!["fire ball"]);
    }

    #[test]
    fn lens_tokens_round_trip() {
        let f = parse_dsl("kind:spell eligible:me").unwrap();
        assert_eq!(f.lens, Some(Lens::Eligible));
        assert_eq!(print_filter(&f), "kind:spell eligible:me");
        let f = parse_dsl("owned:yes level:1").unwrap();
        assert_eq!(f.lens, Some(Lens::Owned));
        assert_eq!(print_filter(&f), "owned:yes level:1");
        assert_eq!(parse_dsl("owned:no").unwrap().lens, None);
        assert!(parse_dsl("eligible:maybe").is_err());
    }

    #[test]
    fn parses_ranges_and_bare_numbers() {
        let f = parse_dsl("level:1..3").unwrap();
        assert_eq!(f.facets.levels, vec![1, 2, 3]);
        let f = parse_dsl("level:3").unwrap();
        assert_eq!(f.facets.levels, vec![3]);
        let f2 = parse_dsl("cost:<=25 ac:>=15 speed:30").unwrap();
        assert_eq!(f2.facets.max_cost_cp, Some(2500));
        let f = parse_dsl("cost:<=50sp").unwrap();
        assert_eq!(f.facets.max_cost_cp, Some(500));
        let f = parse_dsl("cost:<=2pp").unwrap();
        assert_eq!(f.facets.max_cost_cp, Some(2000));
        assert_eq!(f2.facets.min_ac, Some(15));
        assert_eq!(f2.facets.min_speed, Some(30));
    }

    #[test]
    fn cr_and_type_forms() {
        let f = parse_dsl("kind:monster cr:1..3 type:undead").unwrap();
        assert_eq!(f.facets.cr, Some((1.0, 3.0)));
        assert_eq!(f.facets.creature_types, vec!["undead"]);
        assert_eq!(print_filter(&f), "kind:monster cr:1..3 type:undead");
        // Fractions parse and print as the books spell them.
        let f = parse_dsl("cr:1/4").unwrap();
        assert_eq!(f.facets.cr, Some((0.25, 0.25)));
        assert_eq!(print_filter(&f), "cr:1/4");
        let f = parse_dsl("cr:<=1/2").unwrap();
        assert_eq!(print_filter(&f), "cr:<=1/2");
        let f = parse_dsl("cr:>=10").unwrap();
        assert_eq!(print_filter(&f), "cr:>=10");
        assert!(parse_dsl("cr:abc").is_err());
        assert!(parse_dsl("cr:1/0").is_err());
    }

    #[test]
    fn prereq_forms() {
        let f = parse_dsl("prereq:str13 prereq:dex").unwrap();
        assert_eq!(
            f.facets.prereq_abilities,
            vec![("str".into(), 13), ("dex".into(), 0)]
        );
        let f = parse_dsl("prereq:none").unwrap();
        assert!(f.facets.prereq_none);
    }

    #[test]
    fn print_parse_round_trip() {
        let src = "kind:spell kind:feat level:3 school:evocation class:wizard conc:yes \
                   ritual:no cast:bonus-action comp:v comp:s dmg:fire dc:dex attack:attack \
                   range:short duration:concentration prereq:none prereq:str13 \
                   category:weapon weapon:simple wrange:melee armor:heavy property:finesse \
                   cost:<=25 weight:<=20 ac:>=15 rarity:rare attunement:yes size:huge \
                   speed:>=30 die:10 fire \"holy word\"";
        let f = parse_dsl(src).unwrap();
        let printed = print_filter(&f);
        let f2 = parse_dsl(&printed).unwrap();
        assert_eq!(f, f2, "printed: {printed}");
    }

    #[test]
    fn campaign_kinds_round_trip() {
        // The campaign vocabulary parses and prints lowercase, exactly
        // like the SRD kinds (the badge carries the layer, not the kind).
        let src = "kind:npc kind:character kind:location kind:event kind:group \
                   kind:monster kind:lore kind:dungeon kind:item";
        let f = parse_dsl(src).unwrap();
        assert_eq!(
            f.kinds,
            vec![
                WikiKind::Npc,
                WikiKind::Character,
                WikiKind::Location,
                WikiKind::Event,
                WikiKind::Group,
                WikiKind::Monster,
                WikiKind::Lore,
                WikiKind::Dungeon,
                WikiKind::Item,
            ]
        );
        let printed = print_filter(&f);
        let f2 = parse_dsl(&printed).unwrap();
        assert_eq!(f, f2, "printed: {printed}");
        assert_eq!(printed, src);
    }

    #[test]
    fn unknown_key_errors_with_hint() {
        let e = parse_dsl("colour:red").unwrap_err();
        assert!(e.message.contains("unknown filter `colour:`"));
        assert!(e.message.contains("kind:"));
    }

    #[test]
    fn unbalanced_quote_errors() {
        assert!(parse_dsl("\"fire ball").is_err());
    }
}
