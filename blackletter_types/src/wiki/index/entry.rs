//! Typed entry re-fetch behind an id.

use super::*;

/// Re-fetch the typed entry behind an id (the detail pane's path).
/// `custom:`-prefixed indexes route to the library, like the pickers.
#[must_use]
pub fn find_entry<'a>(
    corpus: &'a Corpus,
    library: &'a Library,
    kind: WikiKind,
    index: &str,
) -> Option<WikiEntry<'a>> {
    use crate::library::CUSTOM_PREFIX;
    if let Some(name) = index.strip_prefix(CUSTOM_PREFIX) {
        return match kind {
            WikiKind::Spell => library.spells.get(name).map(WikiEntry::CustomSpell),
            WikiKind::Feat => library.feats.get(name).map(WikiEntry::CustomFeat),
            WikiKind::Feature => library.features.get(name).map(WikiEntry::CustomFeature),
            WikiKind::Item => library.items.get(name).map(WikiEntry::CustomItem),
            WikiKind::Race => library.races.get(name).map(WikiEntry::CustomRace),
            WikiKind::Background => library
                .backgrounds
                .get(name)
                .map(WikiEntry::CustomBackground),
            WikiKind::Trait => library.traits.get(name).map(WikiEntry::CustomTrait),
            _ => None,
        };
    }
    match kind {
        WikiKind::Spell => corpus
            .spells
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Spell),
        WikiKind::Feat => corpus
            .feats
            .iter()
            .find(|f| f.index == index)
            .map(WikiEntry::Feat),
        WikiKind::Feature => corpus
            .features
            .iter()
            .find(|f| f.index == index)
            .map(WikiEntry::Feature),
        WikiKind::Item => corpus
            .items
            .iter()
            .find(|i| i.index == index)
            .map(WikiEntry::Item),
        WikiKind::MagicItem => corpus
            .magic_items
            .iter()
            .find(|m| m.index == index)
            .map(WikiEntry::MagicItem),
        WikiKind::Race => corpus
            .races
            .iter()
            .find(|r| r.index == index)
            .map(WikiEntry::Race),
        WikiKind::Subrace => corpus
            .subraces
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Subrace),
        WikiKind::Class => corpus
            .classes
            .iter()
            .find(|c| c.index == index)
            .map(WikiEntry::Class),
        WikiKind::Subclass => corpus
            .subclasses
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Subclass),
        WikiKind::Background => corpus
            .backgrounds
            .iter()
            .find(|b| b.index == index)
            .map(WikiEntry::Background),
        WikiKind::Trait => corpus
            .traits
            .iter()
            .find(|t| t.index == index)
            .map(WikiEntry::Trait),
        WikiKind::Condition => corpus
            .conditions
            .iter()
            .find(|c| c.index == index)
            .map(WikiEntry::Condition),
        WikiKind::Monster => corpus
            .monsters
            .iter()
            .find(|m| m.index == index)
            .map(WikiEntry::Monster),
        WikiKind::Skill => corpus
            .skills
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Skill),
        WikiKind::RuleSection => corpus
            .rule_sections
            .iter()
            .find(|r| r.index == index)
            .map(WikiEntry::RuleSection),
        // These live only in the campaign layer, which find_entry
        // (corpus + library) cannot reach: the GUI routes campaign
        // rows through CampaignIndex for the detail pane. Monster is
        // NOT in this group — a `#monster` note keeps that routing
        // (its note path matches no monster row), while SRD and pack
        // monster rows resolve above.
        WikiKind::Npc
        | WikiKind::Character
        | WikiKind::Location
        | WikiKind::Event
        | WikiKind::Group
        | WikiKind::Lore
        | WikiKind::Dungeon => None,
    }
}

pub(super) fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}
