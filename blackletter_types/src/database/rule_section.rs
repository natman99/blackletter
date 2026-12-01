#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// Raw `5e-SRD-Rule-Sections.json` entry. NB: `desc` is ONE markdown
/// blob (headers, bold, lists), not the `Vec<String>` the other tables
/// use — stored raw; the wiki renderer strips `#`/`**` markers at
/// render time (no markdown crate).
#[cfg(feature = "serde")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSection {
    pub index: String,
    pub name: String,
    pub desc: String,
    #[serde(default)]
    pub url: String,
}
