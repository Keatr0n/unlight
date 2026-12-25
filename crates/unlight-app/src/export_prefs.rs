//! What the export dialog remembers between runs: the last settings, recent folders and the
//! user's own presets, in one JSON file next to the catalog.
//!
//! The file may have been written by another version, so every part is read on its own and
//! one that doesn't parse falls back to its default instead of discarding the rest.
//! `unlight_output::user_presets` reads the same file for the command line.

use crate::export_plan::{Attribution, ExportPlan, Location, Naming};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{fs, path::Path};
use unlight_output::{ExportPreset, ExportSettings, WatermarkSource};

const VERSION: u32 = 1;
const MAX_RECENT_FOLDERS: usize = 8;
pub const ORIGINAL_PRESET: &str = "Original + XMP";

/// Every choice in the export dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportConfig {
    pub settings: ExportSettings,
    pub original: bool,
    pub location: Location,
    pub naming: Naming,
    pub attribution: Attribution,
}

fn field<T: DeserializeOwned + Default>(object: &Value, name: &str) -> T {
    object
        .get(name)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

impl ExportConfig {
    pub fn plan(&self) -> ExportPlan {
        ExportPlan {
            original: self.original,
            location: self.location.clone(),
            naming: self.naming.clone(),
            attribution: self.attribution.clone(),
        }
    }

    fn insert_into(&self, object: &mut serde_json::Map<String, Value>) {
        let mut put = |name: &str, value: serde_json::Result<Value>| {
            if let Ok(value) = value {
                object.insert(name.to_owned(), value);
            }
        };
        put("settings", serde_json::to_value(&self.settings));
        put("original", serde_json::to_value(self.original));
        put("location", serde_json::to_value(&self.location));
        put("naming", serde_json::to_value(&self.naming));
        put("attribution", serde_json::to_value(&self.attribution));
    }

    pub fn from_json(value: &Value) -> Self {
        Self {
            settings: field(value, "settings"),
            original: field(value, "original"),
            location: field(value, "location"),
            naming: field(value, "naming"),
            attribution: field(value, "attribution"),
        }
    }

    /// Fills in the font of a text watermark, or the image of an image one. A file chosen for
    /// the other kind is ignored, since the user has switched since asking.
    pub fn set_watermark_file(&mut self, font: bool, file: std::path::PathBuf) {
        let Some(mark) = &mut self.settings.watermark else {
            return;
        };
        match (&mut mark.source, font) {
            (WatermarkSource::Text { font, .. }, true) => *font = file,
            (WatermarkSource::Image { path }, false) => *path = file,
            _ => {}
        }
    }

    /// Whether this exports without asking where: there's a folder, or files go beside the
    /// originals.
    pub fn has_destination(&self) -> bool {
        self.location.place == crate::export_plan::Place::SameAsOriginal
            || !self.location.folder.trim().is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub config: ExportConfig,
    pub builtin: bool,
}

pub fn builtin_presets() -> Vec<Preset> {
    let rendered = ExportPreset::builtin().into_iter().map(|preset| Preset {
        name: preset.name,
        config: ExportConfig {
            settings: preset.settings,
            ..ExportConfig::default()
        },
        builtin: true,
    });
    let original = Preset {
        name: ORIGINAL_PRESET.to_owned(),
        config: ExportConfig {
            original: true,
            ..ExportConfig::default()
        },
        builtin: true,
    };
    rendered.chain([original]).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportPrefs {
    pub last: ExportConfig,
    /// Most recent first.
    pub recent_folders: Vec<String>,
    pub user_presets: Vec<Preset>,
    /// Set by every change, cleared when the file is written.
    pub dirty: bool,
}

impl ExportPrefs {
    /// A missing or unreadable file means starting fresh.
    pub fn load(path: &Path) -> Self {
        fs::read(path).map_or_else(|_| Self::default(), |bytes| Self::from_bytes(&bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let Ok(file) = serde_json::from_slice::<Value>(bytes) else {
            return Self::default();
        };
        let recent_folders: Vec<String> = field(&file, "recent_folders");
        let user_presets = file
            .get("presets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|preset| {
                let name = preset.get("name")?.as_str()?.trim().to_owned();
                (!name.is_empty()).then(|| Preset {
                    name,
                    config: ExportConfig::from_json(preset),
                    builtin: false,
                })
            })
            .collect();
        Self {
            last: file.get("last").map(ExportConfig::from_json).unwrap_or_default(),
            recent_folders: recent_folders.into_iter().take(MAX_RECENT_FOLDERS).collect(),
            user_presets,
            dirty: false,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut last = serde_json::Map::new();
        self.last.insert_into(&mut last);
        let presets: Vec<Value> = self
            .user_presets
            .iter()
            .map(|preset| {
                let mut object = serde_json::Map::new();
                object.insert("name".to_owned(), json!(preset.name));
                preset.config.insert_into(&mut object);
                Value::Object(object)
            })
            .collect();
        let file = json!({
            "version": VERSION,
            "last": last,
            "recent_folders": self.recent_folders,
            "presets": presets,
        });
        serde_json::to_vec_pretty(&file).unwrap_or_default()
    }

    /// Writes the file whole or not at all, so a crash can't leave half of it.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::atomic_write::write_atomically(path, &self.to_bytes())
    }

    pub fn presets(&self) -> Vec<Preset> {
        let mut all = builtin_presets();
        all.extend(self.user_presets.iter().cloned());
        all
    }

    pub fn remember_folder(&mut self, folder: &str) {
        let folder = folder.trim();
        if folder.is_empty() {
            return;
        }
        self.recent_folders.retain(|known| known != folder);
        self.recent_folders.insert(0, folder.to_owned());
        self.recent_folders.truncate(MAX_RECENT_FOLDERS);
        self.dirty = true;
    }

    pub fn remember(&mut self, config: &ExportConfig) {
        if self.last != *config {
            self.last = config.clone();
            self.dirty = true;
        }
        if config.location.place == crate::export_plan::Place::Chosen {
            self.remember_folder(&config.location.folder);
        }
    }

    /// `wanted`, or `wanted 2`, `wanted 3`... if some other preset already has it.
    pub fn free_name(&self, wanted: &str, ignoring: Option<&str>) -> String {
        let wanted = wanted.trim();
        let wanted = if wanted.is_empty() { "Untitled" } else { wanted };
        let taken = |name: &str| {
            Some(name) != ignoring && self.presets().iter().any(|preset| preset.name.eq_ignore_ascii_case(name))
        };
        std::iter::once(wanted.to_owned())
            .chain((2..).map(|number| format!("{wanted} {number}")))
            .find(|name| !taken(name))
            .unwrap_or_else(|| wanted.to_owned())
    }

    /// Saves `config` as a new preset and returns the name it got.
    pub fn add_preset(&mut self, name: &str, config: ExportConfig) -> String {
        let name = self.free_name(name, None);
        self.user_presets.push(Preset {
            name: name.clone(),
            config,
            builtin: false,
        });
        self.dirty = true;
        name
    }

    fn user_index(&self, name: &str) -> Option<usize> {
        self.user_presets.iter().position(|preset| preset.name == name)
    }

    pub fn update_preset(&mut self, name: &str, config: ExportConfig) -> bool {
        let Some(index) = self.user_index(name) else {
            return false;
        };
        self.user_presets[index].config = config;
        self.dirty = true;
        true
    }

    /// Returns the new name, or `None` for a built-in or unknown preset.
    pub fn rename_preset(&mut self, name: &str, wanted: &str) -> Option<String> {
        let index = self.user_index(name)?;
        let new_name = self.free_name(wanted, Some(name));
        self.user_presets[index].name = new_name.clone();
        self.dirty = true;
        Some(new_name)
    }

    pub fn delete_preset(&mut self, name: &str) -> bool {
        let Some(index) = self.user_index(name) else {
            return false;
        };
        self.user_presets.remove(index);
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_plan::Place;
    use unlight_output::{FormatSettings, MetadataPolicy};

    fn tweaked() -> ExportConfig {
        let mut config = ExportConfig::default();
        config.settings.filename_template = "{date}_{name}".into();
        config.settings.metadata.policy = MetadataPolicy::None;
        config.location.folder = "/photos/out".into();
        config.location.place = Place::Chosen;
        config.naming.start_number = 40;
        config.attribution.copyright = "© Jane".into();
        config
    }

    #[test]
    fn everything_survives_a_round_trip() {
        let mut prefs = ExportPrefs { last: tweaked(), ..ExportPrefs::default() };
        prefs.remember_folder("/a");
        prefs.remember_folder("/b");
        prefs.add_preset("Mine", tweaked());
        let again = ExportPrefs::from_bytes(&prefs.to_bytes());
        assert_eq!(again.last, prefs.last);
        assert_eq!(again.recent_folders, ["/b", "/a"]);
        assert_eq!(again.user_presets, prefs.user_presets);
    }

    #[test]
    fn nonsense_and_empty_files_mean_defaults() {
        assert_eq!(ExportPrefs::from_bytes(b"not json"), ExportPrefs::default());
        assert_eq!(ExportPrefs::from_bytes(b""), ExportPrefs::default());
        assert_eq!(ExportPrefs::from_bytes(b"[1]"), ExportPrefs::default());
    }

    #[test]
    fn one_broken_part_does_not_cost_the_rest() {
        let json = serde_json::json!({
            "version": 99,
            "last": {
                "settings": {"format": {"format": "webp"}},
                "location": {"folder": "/kept", "a_new_field": 1},
                "naming": "nonsense",
                "extra": true,
            },
            "recent_folders": ["/x", 4],
            "presets": [
                {"name": "Good", "naming": {"start_number": 7}},
                {"name": "", "naming": {}},
                {"naming": {}},
                17,
            ],
        });
        let prefs = ExportPrefs::from_bytes(json.to_string().as_bytes());
        assert_eq!(prefs.last.settings, ExportSettings::default());
        assert_eq!(prefs.last.location.folder, "/kept");
        assert_eq!(prefs.last.naming, Naming::default());
        assert!(prefs.recent_folders.is_empty(), "a wrong-typed list is dropped whole");
        assert_eq!(prefs.user_presets.len(), 1);
        assert_eq!(prefs.user_presets[0].config.naming.start_number, 7);
    }

    #[test]
    fn saving_replaces_the_file_whole_and_leaves_no_partial() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("export.json");
        fs::write(&path, b"old").unwrap();
        let prefs = ExportPrefs { last: tweaked(), ..ExportPrefs::default() };
        prefs.save(&path).unwrap();
        assert_eq!(ExportPrefs::load(&path).last, tweaked());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        assert_eq!(ExportPrefs::load(&directory.path().join("missing.json")), ExportPrefs::default());
    }

    #[test]
    fn the_command_line_reads_the_same_file() {
        let mut prefs = ExportPrefs::default();
        prefs.add_preset("Mine", tweaked());
        let presets = unlight_output::user_presets(&prefs.to_bytes());
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].name, "Mine");
        assert_eq!(presets[0].settings.filename_template, "{date}_{name}");
    }

    #[test]
    fn recent_folders_are_unique_newest_first_and_capped() {
        let mut prefs = ExportPrefs::default();
        for number in 0..12 {
            prefs.remember_folder(&format!("/f{number}"));
        }
        prefs.remember_folder("/f5");
        prefs.remember_folder("  ");
        assert_eq!(prefs.recent_folders.len(), MAX_RECENT_FOLDERS);
        assert_eq!(prefs.recent_folders[0], "/f5");
        assert_eq!(prefs.recent_folders.iter().filter(|folder| *folder == "/f5").count(), 1);
    }

    #[test]
    fn preset_names_stay_unique_and_built_ins_are_protected() {
        let mut prefs = ExportPrefs::default();
        let first = prefs.add_preset("Web JPEG", ExportConfig::default());
        assert_eq!(first, "Web JPEG 2");
        let second = prefs.add_preset("web jpeg 2", ExportConfig::default());
        assert_eq!(second, "web jpeg 2 2");
        assert_eq!(prefs.rename_preset("Web JPEG", "x"), None);
        assert!(!prefs.delete_preset("Web JPEG"));
        assert_eq!(prefs.rename_preset("Web JPEG 2", "Web JPEG 2").as_deref(), Some("Web JPEG 2"));
        assert!(prefs.delete_preset("Web JPEG 2"));
        assert_eq!(prefs.user_presets.len(), 1);
    }

    #[test]
    fn updating_a_preset_replaces_its_settings() {
        let mut prefs = ExportPrefs::default();
        prefs.add_preset("Mine", ExportConfig::default());
        assert!(prefs.update_preset("Mine", tweaked()));
        assert_eq!(prefs.user_presets[0].config, tweaked());
        assert!(!prefs.update_preset("Nope", tweaked()));
    }

    #[test]
    fn changes_mark_the_prefs_dirty_and_no_change_does_not() {
        let mut prefs = ExportPrefs::default();
        prefs.remember(&ExportConfig::default());
        assert!(!prefs.dirty);
        prefs.remember(&tweaked());
        assert!(prefs.dirty);
    }

    #[test]
    fn the_built_ins_cover_every_format_and_the_original() {
        let presets = builtin_presets();
        assert!(presets.iter().any(|preset| preset.config.original));
        assert!(presets.iter().any(|preset| matches!(preset.config.settings.format, FormatSettings::Avif(_))));
        assert!(presets.iter().all(|preset| preset.config.settings.validate().is_ok()));
    }
}
