//! The type catalog: every Blackletter JSON shape the CLI can emit a
//! schema/template for or validate against. One dispatch table so the
//! kind list and the types cannot drift apart.

use clap::ValueEnum;
use schemars::schema_for;
use serde::de::DeserializeOwned;
use serde::Serialize;

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum Kind {
    Spell,
    Item,
    Feature,
    Feat,
    Race,
    Subrace,
    Class,
    Subclass,
    Background,
    Trait,
    Condition,
    Character,
    Build,
}

/// The typed struct each kind validates against. Sheet types for sheet
/// shapes; raw corpus rows where the sheet has no counterpart (subrace,
/// subclass).
pub fn parse_json(kind: Kind, text: &str) -> anyhow::Result<serde_json::Value> {
    use blackletter_types as bt;
    match kind {
        Kind::Spell => parse::<bt::spells::Spell>(text),
        Kind::Item => parse::<bt::Item>(text),
        Kind::Feature => parse::<bt::feature::Feature>(text),
        Kind::Feat => parse::<bt::feat::Feat>(text),
        Kind::Race => parse::<bt::race::Race>(text),
        Kind::Subrace => parse::<bt::database::race::DatabaseSubrace>(text),
        Kind::Class => parse::<bt::class::Class>(text),
        Kind::Subclass => parse::<bt::database::subclass::DatabaseSubclass>(text),
        Kind::Background => parse::<bt::background::Background>(text),
        Kind::Trait => parse::<bt::traits::Trait>(text),
        Kind::Condition => parse::<bt::condition::Condition>(text),
        Kind::Character => parse::<bt::Character>(text),
        Kind::Build => anyhow::bail!("build spec validation arrives with BuildSpec (plan Task 4)"),
    }
}

fn parse<T: DeserializeOwned + Serialize>(text: &str) -> anyhow::Result<serde_json::Value> {
    // serde_path_to_error gives `field.subfield` on failure — the whole
    // point of `check` is naming the offending field.
    let de = &mut serde_json::Deserializer::from_str(text);
    let value: T = serde_path_to_error::deserialize(de)
        .map_err(|e| anyhow::anyhow!("{}: {}", e.path(), e))?;
    Ok(serde_json::to_value(&value)?)
}

pub fn schema_json(kind: Kind) -> anyhow::Result<String> {
    use blackletter_types as bt;
    let schema = match kind {
        Kind::Spell => schema_for!(bt::spells::Spell),
        Kind::Item => schema_for!(bt::Item),
        Kind::Feature => schema_for!(bt::feature::Feature),
        Kind::Feat => schema_for!(bt::feat::Feat),
        Kind::Race => schema_for!(bt::race::Race),
        Kind::Class => schema_for!(bt::class::Class),
        Kind::Background => schema_for!(bt::background::Background),
        Kind::Trait => schema_for!(bt::traits::Trait),
        Kind::Condition => schema_for!(bt::condition::Condition),
        Kind::Character => schema_for!(bt::Character),
        // Corpus-row kinds carry no JsonSchema derive (they mirror the
        // SRD JSON verbatim); `check --as subrace|subclass` still works.
        Kind::Subrace | Kind::Subclass => {
            anyhow::bail!("{kind:?} is a raw corpus-row kind: no JSON Schema; use `check --as {kind:?}`")
        }
        Kind::Build => anyhow::bail!("build schema arrives with BuildSpec (plan Task 4)"),
    };
    Ok(serde_json::to_string_pretty(&schema)?)
}

pub fn template_json(kind: Kind) -> anyhow::Result<String> {
    use blackletter_types as bt;
    match kind {
        Kind::Spell => tpl_default::<bt::spells::Spell>(),
        Kind::Item => tpl_empty::<bt::Item>(),
        Kind::Feature => tpl_default::<bt::feature::Feature>(),
        Kind::Feat => tpl_empty::<bt::feat::Feat>(),
        Kind::Race => tpl_default::<bt::race::Race>(),
        Kind::Subrace => tpl_default::<bt::database::race::DatabaseSubrace>(),
        Kind::Class => tpl_empty::<bt::class::Class>(),
        Kind::Subclass => tpl_default::<bt::database::subclass::DatabaseSubclass>(),
        Kind::Background => tpl_default::<bt::background::Background>(),
        Kind::Trait => tpl_default::<bt::traits::Trait>(),
        Kind::Condition => tpl_empty::<bt::condition::Condition>(),
        Kind::Character => tpl_empty::<bt::Character>(),
        Kind::Build => anyhow::bail!("build template arrives with BuildSpec (plan Task 4)"),
    }
}

fn tpl_default<T: Default + Serialize>() -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(&T::default())?)
}

/// For types without `Default` but with `#[serde(default)]`: the empty
/// object IS the starter instance.
fn tpl_empty<T: DeserializeOwned + Serialize>() -> anyhow::Result<String> {
    let t: T = serde_json::from_str("{}")?;
    Ok(serde_json::to_string_pretty(&t)?)
}
