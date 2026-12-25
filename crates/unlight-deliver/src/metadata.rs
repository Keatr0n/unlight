//! What goes into a file's metadata from what the camera recorded.

use chrono::{DateTime, Datelike, Local, Timelike};
use std::path::Path;
use unlight_output::{CaptureTime, ImageMetadata};
use unlight_raw::Metadata;

fn positive(value: f32) -> Option<f64> {
    (value > 0.0).then_some(f64::from(value))
}

fn named(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

/// LibRaw turns the camera's wall clock into a timestamp using the local zone, so reading it
/// back in that zone recovers what the camera recorded.
fn capture_time(timestamp: i64) -> Option<CaptureTime> {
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

pub fn image_metadata(file: &Path, meta: &Metadata, sequence: u32, rating: u8) -> ImageMetadata {
    ImageMetadata {
        source_name: file.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        sequence,
        rating: (rating > 0).then_some(rating),
        camera_make: named(&meta.make),
        camera_model: named(&meta.model),
        lens: named(&meta.lens),
        capture_time: capture_time(meta.timestamp),
        exposure_seconds: positive(meta.shutter),
        f_number: positive(meta.aperture),
        iso: (meta.iso > 0.0).then_some(meta.iso as u32),
        focal_length_mm: positive(meta.focal_length),
        ..ImageMetadata::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_leaves_out_what_the_file_lacks() {
        let meta = Metadata { make: "Acme".into(), iso: 400.0, ..Metadata::default() };
        let converted = image_metadata(Path::new("/a/IMG_1.ARW"), &meta, 3, 0);
        assert_eq!(converted.source_name, "IMG_1");
        assert_eq!(converted.sequence, 3);
        assert_eq!(converted.camera_make.as_deref(), Some("Acme"));
        assert_eq!(converted.camera_model, None);
        assert_eq!(converted.iso, Some(400));
        assert_eq!(converted.rating, None);
    }

    #[test]
    fn a_rating_comes_through() {
        let converted = image_metadata(Path::new("a.ARW"), &Metadata::default(), 1, 4);
        assert_eq!(converted.rating, Some(4));
    }
}
