//! Where an export lands and what it's called: the folder (chosen, or beside the original),
//! an optional subfolder, the sequence number, and the text that goes into the metadata.
//! The batch worker asks the plan for each photo's number and folder, so this holds every rule
//! about destinations and the worker none.

use anyhow::{Result, bail};
use chrono::{DateTime, Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Command,
    thread,
};
use unlight_catalog::Photo;
use unlight_output::{CaptureTime, ImageMetadata};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    #[default]
    Chosen,
    SameAsOriginal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Location {
    pub place: Place,
    pub folder: String,
    pub use_subfolder: bool,
    /// A file name template, so `{year}` or `{camera}` make one folder per year or camera.
    pub subfolder: String,
    pub create_missing: bool,
    pub open_after: bool,
}

impl Default for Location {
    fn default() -> Self {
        Self {
            place: Place::Chosen,
            folder: String::new(),
            use_subfolder: false,
            subfolder: String::new(),
            create_missing: true,
            open_after: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Naming {
    /// The sequence number of the first photo.
    pub start_number: u32,
    /// What `{text}` stands for.
    pub custom_text: String,
}

impl Default for Naming {
    fn default() -> Self {
        Self {
            start_number: 1,
            custom_text: String::new(),
        }
    }
}

/// Text written into the files' creator and copyright fields. Empty leaves the field alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attribution {
    pub creator: String,
    pub copyright: String,
}

/// Everything about an export except how the pixels are encoded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportPlan {
    /// Copy the raw file and write its XMP sidecar, instead of rendering.
    pub original: bool,
    pub location: Location,
    pub naming: Naming,
    pub attribution: Attribution,
}

/// A leading `~/` means the home folder, as it does in a shell.
pub fn expand_home(text: &str) -> PathBuf {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(text)
}

fn present(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// LibRaw turns the camera's wall clock into a timestamp using the local zone, so reading it
/// back in that zone recovers what the camera recorded.
pub fn capture_time(timestamp: i64) -> Option<CaptureTime> {
    let local = DateTime::from_timestamp(timestamp, 0)?.with_timezone(&Local);
    (timestamp > 0).then(|| CaptureTime {
        year: local.year(),
        month: local.month() as u8,
        day: local.day() as u8,
        hour: local.hour() as u8,
        minute: local.minute() as u8,
        second: local.second() as u8,
        utc_offset_minutes: None,
    })
}

/// What the catalog alone knows about a photo, which is enough for naming a file. The export
/// worker has the raw file's own metadata for the fuller picture.
pub fn metadata_from_catalog(photo: &Photo, rating: u8) -> ImageMetadata {
    let named = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_owned());
    ImageMetadata {
        source_name: photo.path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        rating: (rating > 0).then_some(rating),
        camera_model: named(&photo.camera),
        lens: named(&photo.lens),
        capture_time: photo.capture_time.and_then(capture_time),
        ..ImageMetadata::default()
    }
}

impl ExportPlan {
    /// Fills in what the plan decides about one photo's metadata, and says which folder its
    /// file belongs in. `index` counts from 0 within the job.
    ///
    /// The folder is made if it's missing and the plan allows it.
    pub fn prepare(&self, source: &Path, metadata: &mut ImageMetadata, index: usize) -> Result<PathBuf> {
        metadata.sequence = self.sequence_for(index);
        metadata.custom_text = present(&self.naming.custom_text);
        if let Some(creator) = present(&self.attribution.creator) {
            metadata.creator = Some(creator);
        }
        if let Some(copyright) = present(&self.attribution.copyright) {
            metadata.copyright = Some(copyright);
        }
        let directory = self.directory_for(source, metadata)?;
        self.ensure(&directory)?;
        Ok(directory)
    }

    /// The number `{seq}` stands for in the file of the `index`th photo (counting from 0).
    pub fn sequence_for(&self, index: usize) -> u32 {
        let number = u64::from(self.naming.start_number) + index as u64;
        number.min(u64::from(u32::MAX)) as u32
    }

    /// The folder a photo's file belongs in, made if it's missing and the plan allows it.
    pub fn locate(&self, source: &Path, metadata: &ImageMetadata) -> Result<PathBuf> {
        let directory = self.directory_for(source, metadata)?;
        self.ensure(&directory)?;
        Ok(directory)
    }

    /// Fails early, before any photo is rendered, when every file would fail the same way: no
    /// folder chosen, or one that can't be made. A subfolder made from tokens can only be checked
    /// photo by photo.
    pub fn preflight(&self) -> Result<()> {
        let location = &self.location;
        if location.place == Place::SameAsOriginal {
            return Ok(());
        }
        if location.folder.trim().is_empty() {
            bail!("no export folder is chosen");
        }
        if location.use_subfolder && present(&location.subfolder).is_some() {
            return Ok(());
        }
        self.ensure(&expand_home(&location.folder))
    }

    /// The folder a photo's file goes in, without making it.
    pub fn directory_for(&self, source: &Path, metadata: &ImageMetadata) -> Result<PathBuf> {
        let location = &self.location;
        let mut directory = match location.place {
            Place::SameAsOriginal => match source.parent() {
                Some(parent) => parent.to_owned(),
                None => bail!("{} has no folder", source.display()),
            },
            Place::Chosen => {
                if location.folder.trim().is_empty() {
                    bail!("no export folder is chosen");
                }
                expand_home(&location.folder)
            }
        };
        if location.use_subfolder && present(&location.subfolder).is_some() {
            directory.push(unlight_output::render_name(&location.subfolder, metadata)?);
        }
        Ok(directory)
    }

    fn ensure(&self, directory: &Path) -> Result<()> {
        if directory.is_dir() {
            return Ok(());
        }
        if !self.location.create_missing {
            bail!("{} doesn't exist", directory.display());
        }
        std::fs::create_dir_all(directory)
            .map_err(|error| anyhow::anyhow!("couldn't make {}: {error}", directory.display()))
    }
}

/// When the files go beside the originals and an existing file would be overwritten, the
/// name to use instead if that would be a mistake: the existing file is a photo in the
/// catalog, or a file whose name differs from this one only in case, which is the same file
/// on a drive that ignores case (exFAT, SMB) and the camera's own file whatever the drive.
/// `None` when overwriting is what the user asked for. `siblings` are the names already in
/// the folder.
pub fn name_beside_originals(
    stem: &str,
    extension: &str,
    siblings: &[String],
    is_photo: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let wanted = format!("{stem}.{extension}");
    let lookalike = |name: &String| name.to_lowercase() == wanted.to_lowercase();
    let clash = siblings.iter().any(|name| lookalike(name) && (name != &wanted || is_photo(name)));
    if !clash {
        return None;
    }
    let free = |candidate: &String| !siblings.iter().any(|name| name.to_lowercase() == candidate.to_lowercase());
    (1..)
        .find(|number| free(&format!("{stem}-{number}.{extension}")))
        .map(|number| format!("{stem}-{number}"))
}

/// Shows a folder in the file manager. Returns why not, in words for the user.
pub fn reveal(directory: &Path) -> Result<(), String> {
    let mut opener = Command::new("xdg-open")
        .arg(directory)
        .spawn()
        .map_err(|_| format!("The files are in {}", directory.display()))?;
    thread::spawn(move || opener.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn nothing_is_a_photo(_: &str) -> bool {
        false
    }

    #[test]
    fn a_file_that_differs_only_in_case_is_never_overwritten() {
        let siblings = names(&["DSC1.JPG", "DSC1.ARW"]);
        let stem = name_beside_originals("DSC1", "jpg", &siblings, &nothing_is_a_photo);
        assert_eq!(stem.as_deref(), Some("DSC1-1"));
    }

    #[test]
    fn the_number_skips_names_that_are_taken_whatever_their_case() {
        let siblings = names(&["DSC1.JPG", "dsc1-1.jpg", "DSC1-2.jpg"]);
        let stem = name_beside_originals("DSC1", "jpg", &siblings, &nothing_is_a_photo);
        assert_eq!(stem.as_deref(), Some("DSC1-3"));
    }

    #[test]
    fn an_exact_match_that_is_a_catalog_photo_is_not_overwritten() {
        let siblings = names(&["DSC1.jpg"]);
        let stem = name_beside_originals("DSC1", "jpg", &siblings, &|name| name == "DSC1.jpg");
        assert_eq!(stem.as_deref(), Some("DSC1-1"));
    }

    #[test]
    fn an_earlier_export_that_is_not_a_photo_may_still_be_overwritten() {
        let siblings = names(&["DSC1.jpg", "DSC2.jpg"]);
        assert_eq!(name_beside_originals("DSC1", "jpg", &siblings, &nothing_is_a_photo), None);
        assert_eq!(name_beside_originals("DSC3", "jpg", &siblings, &nothing_is_a_photo), None);
    }

    fn metadata() -> ImageMetadata {
        ImageMetadata {
            source_name: "DSC0001".into(),
            camera_model: Some("X-T5".into()),
            capture_time: Some(CaptureTime {
                year: 2026,
                month: 3,
                day: 14,
                hour: 9,
                minute: 0,
                second: 0,
                utc_offset_minutes: None,
            }),
            ..ImageMetadata::default()
        }
    }

    fn plan_in(folder: &Path) -> ExportPlan {
        ExportPlan {
            location: Location {
                folder: folder.display().to_string(),
                ..Location::default()
            },
            ..ExportPlan::default()
        }
    }

    #[test]
    fn photos_are_numbered_from_the_start_number() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(directory.path());
        plan.naming.start_number = 25;
        let mut meta = metadata();
        plan.prepare(Path::new("/p/a.dng"), &mut meta, 0).unwrap();
        assert_eq!(meta.sequence, 25);
        plan.prepare(Path::new("/p/a.dng"), &mut meta, 3).unwrap();
        assert_eq!(meta.sequence, 28);
    }

    #[test]
    fn a_sequence_past_the_largest_number_stops_there() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(directory.path());
        plan.naming.start_number = u32::MAX;
        let mut meta = metadata();
        plan.prepare(Path::new("/p/a.dng"), &mut meta, 9).unwrap();
        assert_eq!(meta.sequence, u32::MAX);
    }

    #[test]
    fn the_chosen_folder_is_made_when_missing() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("a/b");
        let plan = plan_in(&target);
        let found = plan.prepare(Path::new("/p/a.dng"), &mut metadata(), 0).unwrap();
        assert_eq!(found, target);
        assert!(target.is_dir());
    }

    #[test]
    fn preflight_catches_a_folder_that_can_never_work() {
        let directory = tempfile::tempdir().unwrap();
        assert!(ExportPlan::default().preflight().is_err());
        let made = directory.path().join("new");
        assert!(plan_in(&made).preflight().is_ok());
        assert!(made.is_dir());
        let mut keep_out = plan_in(&directory.path().join("never"));
        keep_out.location.create_missing = false;
        assert!(keep_out.preflight().is_err());
        let file = directory.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(plan_in(&file.join("inside")).preflight().is_err());
        let mut beside = ExportPlan::default();
        beside.location.place = Place::SameAsOriginal;
        assert!(beside.preflight().is_ok());
    }

    #[test]
    fn a_missing_folder_is_an_error_when_making_it_is_off() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(&directory.path().join("gone"));
        plan.location.create_missing = false;
        let error = plan.prepare(Path::new("/p/a.dng"), &mut metadata(), 0).unwrap_err();
        assert!(error.to_string().contains("doesn't exist"), "{error}");
        assert!(!directory.path().join("gone").exists());
    }

    #[test]
    fn no_folder_is_an_error_not_the_current_directory() {
        let plan = ExportPlan::default();
        assert!(plan.prepare(Path::new("/p/a.dng"), &mut metadata(), 0).is_err());
    }

    #[test]
    fn beside_the_original_uses_the_photos_own_folder() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = ExportPlan::default();
        plan.location.place = Place::SameAsOriginal;
        let source = directory.path().join("shoot/a.dng");
        let found = plan.directory_for(&source, &metadata()).unwrap();
        assert_eq!(found, directory.path().join("shoot"));
    }

    #[test]
    fn a_subfolder_template_is_filled_in_and_cannot_escape() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(directory.path());
        plan.location.use_subfolder = true;
        plan.location.subfolder = "{year}-{month}".into();
        let found = plan.prepare(Path::new("/p/a.dng"), &mut metadata(), 0).unwrap();
        assert_eq!(found, directory.path().join("2026-03"));

        plan.location.subfolder = "../../etc/{camera}".into();
        let found = plan.directory_for(Path::new("/p/a.dng"), &metadata()).unwrap();
        assert_eq!(found.parent().unwrap(), directory.path());
    }

    #[test]
    fn a_blank_subfolder_means_none() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(directory.path());
        plan.location.use_subfolder = true;
        plan.location.subfolder = "  ".into();
        let found = plan.directory_for(Path::new("/p/a.dng"), &metadata()).unwrap();
        assert_eq!(found, directory.path());
    }

    #[test]
    fn attribution_only_overrides_what_is_filled_in() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(directory.path());
        plan.attribution.copyright = "© Jane".into();
        plan.naming.custom_text = "wedding".into();
        let mut meta = ImageMetadata {
            creator: Some("camera owner".into()),
            ..metadata()
        };
        plan.prepare(Path::new("/p/a.dng"), &mut meta, 0).unwrap();
        assert_eq!(meta.copyright.as_deref(), Some("© Jane"));
        assert_eq!(meta.creator.as_deref(), Some("camera owner"));
        assert_eq!(meta.custom_text.as_deref(), Some("wedding"));
    }

    #[test]
    fn a_bad_subfolder_template_is_reported() {
        let directory = tempfile::tempdir().unwrap();
        let mut plan = plan_in(directory.path());
        plan.location.use_subfolder = true;
        plan.location.subfolder = "{nope}".into();
        assert!(plan.directory_for(Path::new("/p/a.dng"), &metadata()).is_err());
    }

    #[test]
    fn a_leading_tilde_means_home() {
        if let Some(home) = std::env::var_os("HOME") {
            assert_eq!(expand_home("~/out"), Path::new(&home).join("out"));
        }
        assert_eq!(expand_home(" /a/b "), PathBuf::from("/a/b"));
        assert_eq!(expand_home("~other"), PathBuf::from("~other"));
    }
}
