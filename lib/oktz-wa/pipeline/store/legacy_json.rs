//! Pembaca read-only untuk format JSON legacy saat migrasi.

use std::path::Path;

use serde_json::Value;

pub(super) fn read_settings_json(path: &Path) -> Result<Option<Value>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(path).map_err(|e| format!("baca {}: {e}", path.display()))?;
    let root = serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    Ok(Some(root))
}
