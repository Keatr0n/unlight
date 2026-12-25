//! Reading the presets the app saves, so the command line can use them too. The app's file
//! holds more than export settings, and may come from another version, so each preset is read
//! on its own and the ones that don't parse are left out, as are presets that copy the raw
//! file instead of rendering one.

use crate::ExportPreset;
use serde_json::Value;

/// The presets in an app preferences file, in order. Anything unreadable yields none.
pub fn user_presets(bytes: &[u8]) -> Vec<ExportPreset> {
    let Ok(file) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let Some(presets) = file.get("presets").and_then(Value::as_array) else {
        return Vec::new();
    };
    presets
        .iter()
        .filter(|preset| preset.get("original").and_then(Value::as_bool) != Some(true))
        .filter_map(|preset| serde_json::from_value(preset.clone()).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_presets_are_skipped_and_extra_fields_ignored() {
        let json = r#"{
            "version": 7,
            "presets": [
                {"name": "Mine", "settings": {"filename_template": "{name}_web"}, "location": {"folder": "/x"}},
                {"name": "From the future", "settings": {"format": {"format": "webp"}}},
                {"settings": {}},
                {"name": "Raw copy", "original": true, "settings": {}},
                "nonsense"
            ]
        }"#;
        let presets = user_presets(json.as_bytes());
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].name, "Mine");
        assert_eq!(presets[0].settings.filename_template, "{name}_web");
    }

    #[test]
    fn a_missing_or_corrupt_file_has_no_presets() {
        assert!(user_presets(b"").is_empty());
        assert!(user_presets(b"{\"presets\": 4}").is_empty());
        assert!(user_presets(b"[1,2]").is_empty());
    }
}
