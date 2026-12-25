//! What the export dialog can say before anything is written: how big the files will come out,
//! and what looks wrong with the choices. Blocking notices keep Export disabled; the rest are
//! advice.

use crate::{
    export_plan::{ExportPlan, Place, expand_home},
    export_prefs::ExportConfig,
};
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::Command,
};
use unlight_output::{
    AvifSettings, BitDepth, FormatSettings, JxlMode, JxlSettings, ResizeMode, TiffCompression, output_size,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Export would fail or do nothing useful.
    Blocking,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub severity: Severity,
    pub text: String,
}

fn notice(severity: Severity, text: impl Into<String>) -> Notice {
    Notice {
        severity,
        text: text.into(),
    }
}

/// What the folder is like, found out by looking.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderProbe {
    pub exists: bool,
    pub is_directory: bool,
    /// Whether a file can be made there, or in the nearest folder that exists when this one
    /// doesn't yet.
    pub writable: bool,
    pub free_bytes: Option<u64>,
}

fn nearest_existing(path: &Path) -> Option<&Path> {
    path.ancestors().find(|ancestor| ancestor.exists())
}

fn can_write_in(directory: &Path) -> bool {
    let probe = directory.join(format!(".unlight-write-test-{}", std::process::id()));
    let made = OpenOptions::new().write(true).create_new(true).open(&probe).is_ok();
    if made {
        let _ = fs::remove_file(&probe);
    }
    made
}

/// Free space on the filesystem holding `directory`, from `df`, which every system has. There's
/// no portable way to ask for it without `unsafe`.
fn free_space(directory: &Path) -> Option<u64> {
    let output = Command::new("df").args(["-Pk", "--"]).arg(directory).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let kilobytes: u64 = text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()?;
    Some(kilobytes.saturating_mul(1024))
}

pub fn probe_folder(path: &Path) -> FolderProbe {
    let exists = path.exists();
    let Some(near) = nearest_existing(path) else {
        return FolderProbe::default();
    };
    FolderProbe {
        exists,
        is_directory: path.is_dir(),
        writable: near.is_dir() && can_write_in(near),
        free_bytes: free_space(near),
    }
}

/// The folder to probe for a plan, when it's the same for every photo.
pub fn fixed_folder(plan: &ExportPlan) -> Option<PathBuf> {
    (plan.location.place == Place::Chosen && !plan.location.folder.trim().is_empty())
        .then(|| expand_home(&plan.location.folder))
}

/// A font for text watermarks, since none ships with Unlight: whatever fontconfig calls the
/// default sans, else the first common one found.
pub fn system_font() -> Option<PathBuf> {
    static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let asked = Command::new("fc-match").args(["-f", "%{file}", "sans"]).output().ok();
            let from_fontconfig = asked
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(PathBuf::from)
                .filter(|path| path.is_file());
            from_fontconfig.or_else(|| {
                COMMON_FONTS.iter().map(PathBuf::from).find(|path| path.is_file())
            })
        })
        .clone()
}

const COMMON_FONTS: [&str; 4] = [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/run/current-system/sw/share/X11/fonts/DejaVuSans.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
];

/// Rough bytes per pixel for photographic content. The lossy ones are fitted to real exports of
/// five camera files (smooth sky and noisy foliage differ by about 4 times at the same
/// quality, so the middle of that range is the best one number there is). Good for "about 4 MB", not for planning
/// a disk's contents to the byte.
fn bytes_per_pixel(format: &FormatSettings) -> f64 {
    match format {
        FormatSettings::Jpeg(jpeg) => {
            let quality = f64::from(jpeg.quality);
            // Above 92 the encoder stops discarding detail, and files grow about four times
            // from there to 100.
            let base = 0.00437 * (0.041 * quality.min(92.0)).exp() * (0.174 * (quality - 92.0).max(0.0)).exp();
            match jpeg.subsampling {
                unlight_output::ChromaSubsampling::Yuv444 => base,
                unlight_output::ChromaSubsampling::Yuv420 => base * 0.8,
            }
        }
        FormatSettings::Tiff(tiff) => match (tiff.depth, tiff.compression) {
            (BitDepth::Sixteen, TiffCompression::None) => 6.0,
            (BitDepth::Sixteen, TiffCompression::Deflate) => 4.5,
            (BitDepth::Eight, TiffCompression::None) => 3.0,
            (BitDepth::Eight, TiffCompression::Deflate) => 2.2,
        },
        FormatSettings::Png(png) => match png.depth {
            BitDepth::Sixteen => 3.6,
            BitDepth::Eight => 1.8,
        },
        FormatSettings::JpegXl(JxlSettings { mode, .. }) => match mode {
            JxlMode::Lossless { depth: BitDepth::Sixteen } => 2.8,
            JxlMode::Lossless { depth: BitDepth::Eight } => 1.9,
            JxlMode::Distance(distance) => 0.098 / f64::from(distance.max(0.1)).powf(0.8),
            JxlMode::Quality(quality) => {
                let quality = f64::from(*quality);
                let distance = if quality >= 30.0 { 0.1 + (100.0 - quality) * 0.09 } else { 6.4 + (100.0 - quality).powf(2.5) / 6_000.0 };
                0.098 / distance.max(0.1).powf(0.8)
            }
        },
        FormatSettings::Avif(AvifSettings { quality, .. }) => 0.00817 * (0.03 * f64::from(*quality)).exp(),
    }
}

/// About how many bytes one file will take.
pub fn estimate_bytes(config: &ExportConfig, width: u32, height: u32) -> u64 {
    if config.original {
        return 0;
    }
    let (width, height) = match &config.settings.resize {
        Some(resize) => output_size(width, height, resize),
        None => (width, height),
    };
    let estimate = f64::from(width) * f64::from(height) * bytes_per_pixel(&config.settings.format);
    let limit = match (&config.settings.format, config.settings.max_file_kb) {
        (FormatSettings::Jpeg(_), Some(kilobytes)) => Some(f64::from(kilobytes) * 1024.0),
        _ => None,
    };
    limit.map_or(estimate, |limit| estimate.min(limit)).round() as u64
}

/// The pixel size a photo of this size ends up at, which is its own size without a resize.
pub fn output_dimensions(config: &ExportConfig, width: u32, height: u32) -> (u32, u32) {
    match &config.settings.resize {
        Some(resize) if !config.original => output_size(width, height, resize),
        _ => (width, height),
    }
}

/// "3.2 MB", "840 KB".
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if value >= KB * KB * KB {
        format!("{:.1} GB", value / (KB * KB * KB))
    } else if value >= KB * KB * 10.0 {
        format!("{:.0} MB", value / (KB * KB))
    } else if value >= KB * KB {
        format!("{:.1} MB", value / (KB * KB))
    } else {
        format!("{:.0} KB", (value / KB).max(1.0))
    }
}

fn resize_target(config: &ExportConfig) -> Option<(ResizeMode, bool)> {
    config.settings.resize.map(|resize| (resize.mode, resize.allow_upscale))
}

fn enlarging(config: &ExportConfig, source: Option<[u32; 2]>) -> Option<Notice> {
    let [width, height] = source?;
    let (mode, allow_upscale) = resize_target(config)?;
    let long = width.max(height);
    let wanted_long = match mode {
        ResizeMode::LongEdge(edge) => edge,
        ResizeMode::ShortEdge(edge) => (f64::from(edge) * f64::from(long) / f64::from(width.min(height).max(1))).round() as u32,
        ResizeMode::Megapixels(amount) => (amount * 1e6 * f64::from(long) / f64::from(width.min(height).max(1))).sqrt().round() as u32,
        ResizeMode::Percent(percent) => (f64::from(long) * percent / 100.0).round() as u32,
        ResizeMode::Exact { width: w, height: h, .. } => w.max(h),
    };
    if wanted_long <= long {
        return None;
    }
    Some(if allow_upscale {
        notice(Severity::Warning, "This enlarges the photo, which adds size but no detail.")
    } else {
        notice(Severity::Info, "The photo is smaller than that, so it keeps its own size.")
    })
}

fn template_notices(config: &ExportConfig, count: usize) -> Vec<Notice> {
    let template = &config.settings.filename_template;
    if let Err(error) = unlight_output::validate_template(template) {
        return vec![notice(Severity::Blocking, error.to_string())];
    }
    let distinguishes = template.contains("{name}") || template.contains("{seq}");
    if count < 2 || distinguishes {
        return Vec::new();
    }
    let text = match config.settings.collision {
        unlight_output::CollisionPolicy::Overwrite => {
            "Every photo gets the same file name, so each overwrites the one before it."
        }
        unlight_output::CollisionPolicy::Skip => "Every photo gets the same file name, so only the first is written.",
        unlight_output::CollisionPolicy::Unique => {
            "Every photo gets the same file name, so they will be numbered -1, -2 and so on. Add {name} or {seq} to keep them apart."
        }
    };
    vec![notice(Severity::Warning, text)]
}

fn folder_notices(plan: &ExportPlan, probe: Option<&FolderProbe>, total_bytes: u64) -> Vec<Notice> {
    let location = &plan.location;
    if location.place == Place::SameAsOriginal {
        let mut notices = Vec::new();
        if plan.original {
            notices.push(notice(Severity::Warning, "Copying an original into its own folder makes a duplicate."));
        }
        return notices;
    }
    if location.folder.trim().is_empty() {
        return vec![notice(Severity::Blocking, "Choose a folder to export to.")];
    }
    let Some(probe) = probe else {
        return Vec::new();
    };
    let mut notices = Vec::new();
    if probe.exists && !probe.is_directory {
        return vec![notice(Severity::Blocking, "That path is a file, not a folder.")];
    }
    if !probe.exists && !location.create_missing {
        notices.push(notice(Severity::Blocking, "That folder doesn't exist, and making it is switched off."));
    } else if !probe.writable {
        notices.push(notice(Severity::Blocking, "Unlight can't write to that folder."));
    }
    if let Some(free) = probe.free_bytes
        && total_bytes > free
    {
        notices.push(notice(
            Severity::Warning,
            format!("There may not be enough room: about {} needed, {} free.", format_bytes(total_bytes), format_bytes(free)),
        ));
    }
    notices
}

fn watermark_notices(config: &ExportConfig) -> Vec<Notice> {
    use unlight_output::WatermarkSource;
    let Some(watermark) = &config.settings.watermark else {
        return Vec::new();
    };
    match &watermark.source {
        WatermarkSource::Text { text, font, .. } => {
            if text.trim().is_empty() {
                vec![notice(Severity::Blocking, "The watermark has no text.")]
            } else if !font.is_file() {
                vec![notice(Severity::Blocking, "The watermark's font file can't be found.")]
            } else {
                Vec::new()
            }
        }
        WatermarkSource::Image { path } if !path.is_file() => {
            vec![notice(Severity::Blocking, "The watermark's image can't be found.")]
        }
        WatermarkSource::Image { .. } => Vec::new(),
    }
}

/// Everything worth telling the user about these choices. `source` is the focused photo's
/// size, when known, and `probe` is what looking at the folder found.
pub fn notices(config: &ExportConfig, count: usize, source: Option<[u32; 2]>, probe: Option<&FolderProbe>) -> Vec<Notice> {
    let plan = config.plan();
    let per_file = source.map_or(0, |[width, height]| estimate_bytes(config, width, height));
    let total = per_file.saturating_mul(count as u64);
    let mut all = folder_notices(&plan, probe, total);
    if !config.original {
        if let Err(error) = config.settings.validate()
            && !matches!(error, unlight_output::Error::Template(_))
        {
            all.push(notice(Severity::Blocking, error.to_string()));
        }
        all.extend(template_notices(config, count));
        all.extend(enlarging(config, source));
        all.extend(size_limit_notice(config, source));
        all.extend(watermark_notices(config));
        if config.settings.ppi.is_some() && config.settings.metadata.policy == unlight_output::MetadataPolicy::None {
            all.push(notice(Severity::Info, "Resolution is stored with the metadata, so it isn't written when metadata is off."));
        }
    }
    all
}

/// The quality below which a size limit makes a JPEG look poor.
const LOW_QUALITY: u8 = 30;

/// A warning when the size limit is so low that, by the estimate, the quality search would have
/// to go under `LOW_QUALITY` to fit it.
fn size_limit_notice(config: &ExportConfig, source: Option<[u32; 2]>) -> Option<Notice> {
    let (FormatSettings::Jpeg(jpeg), Some(kilobytes), Some([width, height])) =
        (&config.settings.format, config.settings.max_file_kb, source)
    else {
        return None;
    };
    let (width, height) = output_dimensions(config, width, height);
    let limit = f64::from(kilobytes) * 1024.0;
    let mut at_floor = *jpeg;
    at_floor.quality = LOW_QUALITY;
    let floor = f64::from(width) * f64::from(height) * bytes_per_pixel(&FormatSettings::Jpeg(at_floor));
    (jpeg.quality > LOW_QUALITY && floor > limit).then(|| {
        notice(
            Severity::Warning,
            format!("{kilobytes} KB is too small for this size, so the quality would fall below {LOW_QUALITY}. Raise the limit or shrink the photo."),
        )
    })
}

pub fn blocked(notices: &[Notice]) -> bool {
    notices.iter().any(|notice| notice.severity == Severity::Blocking)
}

#[cfg(test)]
mod tests {
    use super::*;
    use unlight_output::{
        AvifDepth, ChromaSubsampling, CollisionPolicy, JpegEffort, JpegSettings, ResizeSettings,
    };

    fn jpeg(quality: u8) -> ExportConfig {
        let mut config = ExportConfig::default();
        config.settings.format = FormatSettings::Jpeg(JpegSettings {
            quality,
            subsampling: ChromaSubsampling::Yuv444,
            effort: JpegEffort::Fast,
        });
        config.location.folder = "/tmp".into();
        config
    }

    /// Bytes per pixel of real exports of five camera files at 3000 pixels on the long edge,
    /// lowest and highest, measured with `tests/export_samples.rs`.
    const MEASURED: [(&str, f64, f64); 6] = [
        ("jpeg q100", 0.557, 1.055),
        ("jpeg q92", 0.116, 0.311),
        ("jpeg q75", 0.058, 0.154),
        ("jxl q85", 0.036, 0.146),
        ("avif q70", 0.032, 0.139),
        ("tiff16 deflate", 4.65, 4.65),
    ];

    #[test]
    fn the_estimate_sits_within_about_two_times_of_what_real_files_took() {
        let formats = [
            jpeg(100).settings.format,
            jpeg(92).settings.format,
            jpeg(75).settings.format,
            FormatSettings::JpegXl(JxlSettings { mode: JxlMode::Quality(85), effort: 3 }),
            FormatSettings::Avif(AvifSettings { quality: 70, depth: AvifDepth::Ten, speed: 10 }),
            FormatSettings::Tiff(unlight_output::TiffSettings { depth: BitDepth::Sixteen, compression: TiffCompression::Deflate }),
        ];
        for ((label, lowest, highest), format) in MEASURED.into_iter().zip(formats) {
            let estimate = bytes_per_pixel(&format);
            assert!(estimate / highest < 2.2 && lowest / estimate < 2.2, "{label}: {estimate} against {lowest}..{highest}");
        }
    }

    fn probe_ok() -> FolderProbe {
        FolderProbe { exists: true, is_directory: true, writable: true, free_bytes: Some(u64::MAX) }
    }

    fn texts(notices: &[Notice]) -> Vec<&str> {
        notices.iter().map(|notice| notice.text.as_str()).collect()
    }

    #[test]
    fn higher_quality_and_more_pixels_make_bigger_files() {
        let low = estimate_bytes(&jpeg(60), 6000, 4000);
        let high = estimate_bytes(&jpeg(95), 6000, 4000);
        assert!(low < high);
        assert!(estimate_bytes(&jpeg(90), 3000, 2000) < estimate_bytes(&jpeg(90), 6000, 4000));
        let megabytes = estimate_bytes(&jpeg(92), 6000, 4000) as f64 / 1e6;
        assert!((2.8..7.5).contains(&megabytes), "{megabytes} MB for a 24 MP q92 JPEG, which real files made 2.8 to 7.5 MB");
    }

    #[test]
    fn a_resize_shrinks_the_estimate_and_a_size_limit_caps_it() {
        let mut config = jpeg(92);
        let full = estimate_bytes(&config, 6000, 4000);
        config.settings.resize = Some(ResizeSettings { mode: ResizeMode::LongEdge(1500), allow_upscale: false });
        assert!(estimate_bytes(&config, 6000, 4000) < full / 10);
        assert_eq!(output_dimensions(&config, 6000, 4000), (1500, 1000));
        config.settings.resize = None;
        config.settings.max_file_kb = Some(500);
        assert_eq!(estimate_bytes(&config, 6000, 4000), 500 * 1024);
    }

    #[test]
    fn every_format_has_a_positive_estimate() {
        for (format, _) in crate::state::transfer::ExportFormat::ALL {
            let mut config = ExportConfig::default();
            config.settings.format = format.default_settings();
            assert!(estimate_bytes(&config, 4000, 3000) > 0, "{format:?}");
        }
        let avif = FormatSettings::Avif(AvifSettings { quality: 70, depth: AvifDepth::Ten, speed: 6 });
        assert!(bytes_per_pixel(&avif) < bytes_per_pixel(&jpeg(70).settings.format));
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(format_bytes(0), "1 KB");
        assert_eq!(format_bytes(840 * 1024), "840 KB");
        assert_eq!(format_bytes(3_400_000), "3.2 MB");
        assert_eq!(format_bytes(25 * 1024 * 1024), "25 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn no_folder_blocks_export() {
        let mut config = jpeg(90);
        config.location.folder.clear();
        let found = notices(&config, 1, None, None);
        assert!(blocked(&found));
        config.location.place = Place::SameAsOriginal;
        assert!(!blocked(&notices(&config, 1, None, None)));
    }

    #[test]
    fn an_unwritable_or_missing_folder_blocks() {
        let config = jpeg(90);
        let unwritable = FolderProbe { writable: false, ..probe_ok() };
        assert!(blocked(&notices(&config, 1, None, Some(&unwritable))));
        let missing = FolderProbe { exists: false, is_directory: false, ..probe_ok() };
        assert!(!blocked(&notices(&config, 1, None, Some(&missing))));
        let mut keep_out = config.clone();
        keep_out.location.create_missing = false;
        assert!(blocked(&notices(&keep_out, 1, None, Some(&missing))));
        let file = FolderProbe { is_directory: false, ..probe_ok() };
        assert!(blocked(&notices(&config, 1, None, Some(&file))));
    }

    #[test]
    fn too_little_room_is_a_warning_with_the_numbers() {
        let config = jpeg(92);
        let tight = FolderProbe { free_bytes: Some(1024 * 1024), ..probe_ok() };
        let found = notices(&config, 50, Some([6000, 4000]), Some(&tight));
        assert!(!blocked(&found));
        assert!(texts(&found).iter().any(|text| text.contains("enough room")), "{found:?}");
        assert!(notices(&config, 50, Some([6000, 4000]), Some(&probe_ok())).is_empty());
    }

    #[test]
    fn a_template_that_cannot_tell_photos_apart_warns_only_for_batches() {
        let mut config = jpeg(90);
        config.settings.filename_template = "holiday".into();
        assert!(notices(&config, 1, None, Some(&probe_ok())).is_empty());
        let found = notices(&config, 3, None, Some(&probe_ok()));
        assert_eq!(found.len(), 1);
        config.settings.collision = CollisionPolicy::Overwrite;
        assert!(texts(&notices(&config, 3, None, Some(&probe_ok()))).iter().any(|text| text.contains("overwrites")));
        config.settings.filename_template = "holiday_{seq}".into();
        assert!(notices(&config, 3, None, Some(&probe_ok())).is_empty());
    }

    #[test]
    fn a_broken_template_blocks_once() {
        let mut config = jpeg(90);
        config.settings.filename_template = "{nope}".into();
        let found = notices(&config, 2, None, Some(&probe_ok()));
        assert_eq!(found.iter().filter(|notice| notice.severity == Severity::Blocking).count(), 1);
    }

    #[test]
    fn enlarging_is_a_warning_and_a_refused_enlargement_is_a_note() {
        let mut config = jpeg(90);
        config.settings.resize = Some(ResizeSettings { mode: ResizeMode::LongEdge(8000), allow_upscale: true });
        let found = notices(&config, 1, Some([6000, 4000]), Some(&probe_ok()));
        assert_eq!(found[0].severity, Severity::Warning);
        config.settings.resize = Some(ResizeSettings { mode: ResizeMode::LongEdge(8000), allow_upscale: false });
        let found = notices(&config, 1, Some([6000, 4000]), Some(&probe_ok()));
        assert_eq!(found[0].severity, Severity::Info);
        config.settings.resize = Some(ResizeSettings { mode: ResizeMode::LongEdge(2000), allow_upscale: true });
        assert!(notices(&config, 1, Some([6000, 4000]), Some(&probe_ok())).is_empty());
    }

    #[test]
    fn a_watermark_with_nothing_to_draw_blocks() {
        use unlight_output::{Anchor, WatermarkSettings, WatermarkSource};
        let mut config = jpeg(90);
        let watermark = |source| WatermarkSettings { source, anchor: Anchor::BottomRight, opacity: 0.5, scale: 0.2, inset: 0.02 };
        config.settings.watermark = Some(watermark(WatermarkSource::Text {
            text: "".into(),
            font: "/nope.ttf".into(),
            color: [255; 3],
        }));
        assert!(blocked(&notices(&config, 1, None, Some(&probe_ok()))));
        config.settings.watermark = Some(watermark(WatermarkSource::Image { path: "/nope.png".into() }));
        assert!(blocked(&notices(&config, 1, None, Some(&probe_ok()))));
    }

    #[test]
    fn probing_finds_a_writable_folder_and_leaves_nothing_behind() {
        let directory = tempfile::tempdir().unwrap();
        let probe = probe_folder(directory.path());
        assert!(probe.exists && probe.is_directory && probe.writable);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        let below = probe_folder(&directory.path().join("not/yet"));
        assert!(!below.exists && below.writable);
        assert!(!probe_folder(Path::new("/proc/definitely/not/here")).writable);
    }

    #[test]
    fn a_very_low_size_limit_warns_that_the_quality_would_fall_under_thirty() {
        let mut config = jpeg(90);
        config.settings.max_file_kb = Some(20);
        let found = notices(&config, 1, Some([6000, 4000]), None);
        assert!(found.iter().any(|n| n.severity == Severity::Warning && n.text.contains("below 30")), "{found:?}");
        config.settings.max_file_kb = Some(4000);
        let found = notices(&config, 1, Some([6000, 4000]), None);
        assert!(!found.iter().any(|n| n.text.contains("below 30")), "{found:?}");
    }
}
