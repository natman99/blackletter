//! Build/diff/save helpers and the CallToolResult shapers.

use super::*;

pub(super) fn tool_text(msg: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(msg)])
}

impl RulesTools {
    pub(super) fn build_character_value(
        &self,
        spec: &Value,
        seed: Option<u64>,
    ) -> Result<Value, String> {
        let spec: BuildSpec =
            serde_json::from_value(spec.clone()).map_err(|e| format!("spec JSON: {e}"))?;
        let mut c = execute_build(&self.corpus, &spec, seed).map_err(|e| format!("{e:#}"))?;
        // The sheet carries its own recipe (workshop plan).
        c.spec = Some(spec);
        serde_json::to_value(&c).map_err(|e| e.to_string())
    }

    pub(super) fn diff_sheets_value(&self, a: &Value, b: &Value) -> Result<Value, String> {
        let a: Character = serde_json::from_value(a.clone()).map_err(|e| e.to_string())?;
        let b: Character = serde_json::from_value(b.clone()).map_err(|e| e.to_string())?;
        serde_json::to_value(diff_characters(&a, &b)).map_err(|e| e.to_string())
    }

    pub(super) fn save_character_value(
        &self,
        path: &str,
        character: &Value,
        overwrite: bool,
    ) -> Result<Value, String> {
        // Re-validate through the engine type: a malformed agent write
        // never lands on disk. Character's serde is lenient (defaults
        // everywhere), so also demand the identity fields a real sheet
        // must carry — `{"nope": 1}` must not save as a blank sheet.
        if character.get("name").and_then(Value::as_str).is_none()
            || character.get("classes").is_none()
        {
            return Err(
                "character JSON must carry name and classes (schema:                  `blackletter_cli schema character`)"
                    .into(),
            );
        }
        let c: Character = serde_json::from_value(character.clone()).map_err(|e| e.to_string())?;
        let target = std::path::Path::new(path);
        if target.exists() && !overwrite {
            return Err(format!(
                "{path} already exists — pass overwrite:true to replace it, or save under a new name                  (the desktop app may have this sheet open; it will refuse to clobber this write,                  but two agents overwriting each other is on you)"
            ));
        }
        let json = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
        let tmp = target.with_extension("json.tmp");
        std::fs::write(&tmp, &json).map_err(|e| format!("writing {tmp:?}: {e}"))?;
        std::fs::rename(&tmp, target).map_err(|e| format!("renaming into {path}: {e}"))?;
        Ok(json!({
            "saved": path,
            "name": c.name,
            "level": c.classes.total_level(),
        }))
    }
}

pub(super) fn tool_json(v: Value) -> CallToolResult {
    // Compact, not pretty: agents parse JSON fine and tokens are precious.
    CallToolResult::success(vec![ContentBlock::text(v.to_string())])
}

pub(super) fn tool_error(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

/// The plan's recap URI (plan §Phase 4b-1).
pub(super) const VTT_LOG_URI: &str = "vtt://session/log";
