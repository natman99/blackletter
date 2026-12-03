// Campaign-kind vocabulary: the vault's `#tags` projected onto entity
// kinds. The tag IS the claim — an unmapped tag (`#quote`, `#dice`) is
// not a kind, it is just a tag, and stays visible as one.

/// One campaign entity kind, named from the vault's own tag vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CampaignKind {
    Npc,
    Character,
    Location,
    Event,
    Group,
    Item,
    Monster,
    Lore,
    Dungeon,
}

impl CampaignKind {
    /// The tag that claims this kind, case-insensitively. Unknown tags
    /// are not kinds (ruling: the census of unmapped tags is a feature,
    /// not something to swallow into `Other`).
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim().to_ascii_lowercase().as_str() {
            "npc" => Some(Self::Npc),
            "character" => Some(Self::Character),
            "location" => Some(Self::Location),
            "event" => Some(Self::Event),
            "group" => Some(Self::Group),
            "item" => Some(Self::Item),
            "monster" => Some(Self::Monster),
            "lore" => Some(Self::Lore),
            "dungeon" => Some(Self::Dungeon),
            _ => None,
        }
    }

    /// Rail/label spelling.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Npc => "NPC",
            Self::Character => "Character",
            Self::Location => "Location",
            Self::Event => "Event",
            Self::Group => "Group",
            Self::Item => "Item",
            Self::Monster => "Monster",
            Self::Lore => "Lore",
            Self::Dungeon => "Dungeon",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_vocabulary_maps_and_unmapped_tags_are_not_kinds() {
        for (tag, kind) in [
            ("npc", CampaignKind::Npc),
            ("NPC", CampaignKind::Npc),
            ("character", CampaignKind::Character),
            ("location", CampaignKind::Location),
            ("event", CampaignKind::Event),
            ("group", CampaignKind::Group),
            ("item", CampaignKind::Item),
            ("monster", CampaignKind::Monster),
            ("lore", CampaignKind::Lore),
            ("dungeon", CampaignKind::Dungeon),
        ] {
            assert_eq!(CampaignKind::from_tag(tag), Some(kind), "{tag}");
        }
        for tag in ["quote", "dice", "session", ""] {
            assert_eq!(CampaignKind::from_tag(tag), None, "{tag} is not a kind");
        }
    }
}
