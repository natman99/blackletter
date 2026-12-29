//! The recap resource's value-level logic.

use super::*;

/// The recap resource's logic lives here (value-level, like the
/// tool helpers): the ServerHandler impl stays a thin async wrapper.
impl RulesTools {
    /// The advertised resources (empty without `--vtt-log`, polite
    /// like the vault tools). Value-level so the test needs no live
    /// service (RequestContext requires a real Peer).
    pub(crate) fn vtt_log_resources(&self) -> Vec<Resource> {
        if self.vtt_log.is_some() {
            vec![
                Resource::new(VTT_LOG_URI, "session-log")
                    .with_title("VTT session log")
                    .with_description(
                        "The tactical table's event ledger (plan \u{a7}Phase 4b-1): replayed \
                     from the WAL, starred rows leading. Re-read per request.",
                    )
                    .with_mime_type("text/markdown"),
            ]
        } else {
            Vec::new()
        }
    }

    /// The resource's text body (the recap). Value-level like the
    /// other tool helpers: errors are strings, the handler maps
    /// them to resource-not-found.
    pub(crate) fn vtt_log_recap_value(&self) -> Result<String, String> {
        let path = self
            .vtt_log
            .as_ref()
            .ok_or_else(|| "no --vtt-log configured on this server".to_string())?;
        crate::recap::recap_file(path).map_err(|e| e.to_string())
    }
}
