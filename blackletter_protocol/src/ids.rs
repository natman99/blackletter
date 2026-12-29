//! Table-side identifiers. Per the plan's ID strategy: table-side
//! refs are UUIDs (stable across renames, decoy renames included);
//! corpus lookups keep 5e-database slugs and never appear here.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_newtype {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            #[must_use]
            pub fn new_v4() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

id_newtype!(
    OpId,
    "Client-generated idempotency key for a ClientCommand."
);
id_newtype!(
    SessionId,
    "One connected client session (reconnects get a new one; op_id dedup is per-table, bounded)."
);
id_newtype!(TokenId, "A token on the tactical table.");
id_newtype!(
    EncounterId,
    "An encounter instance (macro rooms bridge in via Room::tactical_link)."
);
id_newtype!(ZoneId, "A spatial zone (AoE, aura, hazard).");
id_newtype!(
    EffectLinkId,
    "A concentration/status link binding zones+statuses to one teardown."
);
id_newtype!(
    TxId,
    "A transaction group: N commands sharing a tx_id undo/redo as ONE unit (an AoE turn's N damage commands revert with one u)."
);
