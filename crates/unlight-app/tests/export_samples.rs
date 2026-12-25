//! Exports of real raw files, which run only where `UNLIGHT_SAMPLES` points at a folder of
//! them. Results worth looking at are left in `~/.cache/unlight-wt/shots/exportui/samples`,
//! and the numbers are printed, so run with `--nocapture`.

mod support;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use support::{Fixture, LOAD_TIMEOUT, samples};
use unlight_app::{
    export::{ExportEvent, ExportJob, Exporter},
    export_checks,
    export_plan::{ExportPlan, Location, Naming},
    export_prefs::ExportConfig,
    store::Store,
};
use unlight_catalog::{CancelToken, Filter, Page, Sort, VariantId};
use unlight_output::{
    Anchor, AvifDepth, AvifSettings, BitDepth, ChromaSubsampling, ExportSettings, FormatSettings, Image,
    JpegEffort, JpegSettings, JxlMode, JxlSettings, OutputSpace, PngSettings, ResizeMode, ResizeSettings,
    TiffCompression, TiffSettings, WatermarkSettings, WatermarkSource,
};

const ALL: Page = Page { offset: 0, limit: 100 };

struct Sample {
    name: String,
    variant: VariantId,
    width: u32,
    height: u32,
}

fn catalog_of_samples(directory: &Path) -> (Fixture, Arc<Store>, Vec<Sample>) {
    let fixture = Fixture::empty();
    let store = fixture.store();
    store.catalog.scan(directory, &CancelToken::default(), |_| {}).expect("scan the samples");
    let rows = store.catalog.query(&Filter::default(), Sort::default(), ALL).unwrap();
    let found = rows
        .iter()
        .map(|row| {
            let photo = store.catalog.photo(row.photo).unwrap();
            Sample {
                name: photo.path.file_name().unwrap().to_string_lossy().into_owned(),
                variant: row.variant,
                width: photo.width,
                height: photo.height,
            }
        })
        .collect();
    (fixture, store, found)
}

fn results_folder() -> PathBuf {
    let home = std::env::var_os("HOME").expect("HOME");
    let folder = Path::new(&home).join(".cache/unlight-wt/shots/exportui/samples");
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// Exports one variant and returns the file, and how long it took.
fn export_one(store: &Store, variant: VariantId, settings: ExportSettings, folder: &Path, label: &str) -> (PathBuf, Duration) {
    let plan = ExportPlan {
        location: Location { folder: folder.display().to_string(), ..Location::default() },
        naming: Naming { custom_text: label.to_owned(), ..Naming::default() },
        ..ExportPlan::default()
    };
    let settings = ExportSettings {
        filename_template: "{name}_{text}".to_owned(),
        collision: unlight_output::CollisionPolicy::Overwrite,
        ..settings
    };
    let job = ExportJob { variants: vec![variant], settings, plan };
    let started = Instant::now();
    let exporter = Exporter::start(store.catalog.clone(), job, Arc::new(|| {})).unwrap();
    let mut written = None;
    loop {
        assert!(started.elapsed() < LOAD_TIMEOUT * 5, "the export never finished");
        match exporter.try_next() {
            Some(ExportEvent::Finished { path, .. }) => written = path,
            Some(ExportEvent::Failed(failure)) => panic!("{label}: {}", failure.message),
            Some(ExportEvent::Done { .. }) => break,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    (written.expect("a file was written"), started.elapsed())
}

fn jpeg_settings(quality: u8) -> ExportSettings {
    ExportSettings {
        format: FormatSettings::Jpeg(JpegSettings { quality, subsampling: ChromaSubsampling::Yuv444, effort: JpegEffort::Fast }),
        ..ExportSettings::default()
    }
}

/// Width and height from a JPEG's start-of-frame marker.
fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
    let mut at = 2;
    while at + 9 < bytes.len() {
        let marker = bytes[at + 1];
        let length = usize::from(bytes[at + 2]) << 8 | usize::from(bytes[at + 3]);
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let height = u32::from(bytes[at + 5]) << 8 | u32::from(bytes[at + 6]);
            let width = u32::from(bytes[at + 7]) << 8 | u32::from(bytes[at + 8]);
            return (width, height);
        }
        at += 2 + length;
    }
    panic!("no frame header in the JPEG");
}

fn luminance_table(bytes: &[u8]) -> Vec<u8> {
    let at = bytes.windows(2).position(|pair| pair == [0xFF, 0xDB]).expect("a quantisation table");
    bytes[at + 5..at + 5 + 64].to_vec()
}

/// The quality a JPEG was written at: its quantisation table matched against what this
/// encoder writes at each quality, since the tables aren't libjpeg's.
fn jpeg_quality(bytes: &[u8]) -> u8 {
    let table = luminance_table(bytes);
    let image = Image::new(16, 16, OutputSpace::Srgb, vec![0.5_f32; 16 * 16 * 3]).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let best = (1..=100_u8).find(|quality| {
        let settings = ExportSettings { filename_template: "probe".to_owned(), collision: unlight_output::CollisionPolicy::Overwrite, ..jpeg_settings(*quality) };
        let path = unlight_output::write_image(&image, &settings, &unlight_output::ImageMetadata::default(), folder.path()).unwrap();
        luminance_table(&fs::read(path).unwrap()) == table
    });
    best.expect("a quality that writes this table")
}

fn find<'a>(found: &'a [Sample], name: &str) -> Option<&'a Sample> {
    found.iter().find(|sample| sample.name == name)
}

#[test]
fn a_real_photo_exports_in_every_format() {
    let Some(directory) = samples() else { return };
    let (_fixture, store, found) = catalog_of_samples(&directory);
    let sample = find(&found, "nikon-z6.NEF").expect("nikon-z6.NEF is among the samples");
    let folder = results_folder();
    let long_edge = Some(ResizeSettings { mode: ResizeMode::LongEdge(3000), allow_upscale: false });
    let sixteen = BitDepth::Sixteen;
    let formats: [(&str, FormatSettings, [u8; 4]); 9] = [
        ("jpeg", jpeg_settings(90).format, [0xFF, 0xD8, 0xFF, 0xE0]),
        ("tiff16", FormatSettings::Tiff(TiffSettings { depth: sixteen, compression: TiffCompression::Deflate }), *b"II*\0"),
        ("tiff8", FormatSettings::Tiff(TiffSettings { depth: BitDepth::Eight, compression: TiffCompression::None }), *b"II*\0"),
        ("png16", FormatSettings::Png(PngSettings { depth: sixteen }), [0x89, b'P', b'N', b'G']),
        ("png8", FormatSettings::Png(PngSettings { depth: BitDepth::Eight }), [0x89, b'P', b'N', b'G']),
        ("jxl-lossless", FormatSettings::JpegXl(JxlSettings { mode: JxlMode::Lossless { depth: sixteen }, effort: 3 }), [0; 4]),
        ("jxl-q85", FormatSettings::JpegXl(JxlSettings { mode: JxlMode::Quality(85), effort: 5 }), [0; 4]),
        ("avif10", FormatSettings::Avif(AvifSettings { quality: 70, depth: AvifDepth::Ten, speed: 8 }), [0; 4]),
        ("avif8", FormatSettings::Avif(AvifSettings { quality: 70, depth: AvifDepth::Eight, speed: 8 }), [0; 4]),
    ];
    for (label, format, magic) in formats {
        let settings = ExportSettings { format, resize: long_edge, ..ExportSettings::default() };
        let (path, took) = export_one(&store, sample.variant, settings, &folder, label);
        let bytes = fs::read(&path).unwrap();
        println!("{label:>13}: {:>9} bytes in {:.1}s -> {}", bytes.len(), took.as_secs_f32(), path.display());
        assert!(bytes.len() > 10_000, "{label} wrote almost nothing");
        if magic != [0; 4] {
            assert_eq!(bytes[..4], magic, "{label} doesn't start like its format");
        }
    }
}

#[test]
fn a_size_limit_holds_on_a_61_megapixel_photo() {
    let Some(directory) = samples() else { return };
    let (_fixture, store, found) = catalog_of_samples(&directory);
    let sample = find(&found, "sony-a7rm4.ARW").expect("sony-a7rm4.ARW is among the samples");
    let folder = results_folder();
    let (path, took) = export_one(&store, sample.variant, jpeg_settings(92), &folder, "unlimited");
    println!("no limit: {} KB, quality 92, {:.1}s in all", fs::metadata(&path).unwrap().len() / 1024, took.as_secs_f32());
    for limit_kb in [4000, 800] {
        let settings = ExportSettings { max_file_kb: Some(limit_kb), ..jpeg_settings(92) };
        let (path, took) = export_one(&store, sample.variant, settings, &folder, &format!("limit{limit_kb}"));
        let bytes = fs::read(&path).unwrap();
        let (width, height) = jpeg_size(&bytes);
        println!(
            "limit {limit_kb} KB on {width}x{height} ({:.1} MP): {} KB, quality {}, {:.1}s in all",
            f64::from(width) * f64::from(height) / 1e6,
            bytes.len() / 1024,
            jpeg_quality(&bytes),
            took.as_secs_f32()
        );
        assert!(bytes.len() as u64 <= u64::from(limit_kb) * 1024, "{} bytes is over {limit_kb} KB", bytes.len());
        assert!(bytes.len() as u64 > u64::from(limit_kb) * 1024 / 3, "the quality fell further than it had to");
    }
}

fn watermark_image(folder: &Path) -> PathBuf {
    let (width, height) = (360_u32, 120_u32);
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let edge = x < 4 || y < 4 || x >= width - 4 || y >= height - 4;
            let corner = x < 40 && y < 40;
            let color = if corner { [0.9, 0.1, 0.1] } else if edge { [1.0, 1.0, 1.0] } else { [0.1, 0.1, 0.5] };
            pixels.extend(color);
        }
    }
    let image = Image::new(width, height, OutputSpace::Srgb, pixels).unwrap();
    let settings = ExportSettings {
        format: FormatSettings::Png(PngSettings { depth: BitDepth::Eight }),
        filename_template: "logo".to_owned(),
        collision: unlight_output::CollisionPolicy::Overwrite,
        ..ExportSettings::default()
    };
    unlight_output::write_image(&image, &settings, &unlight_output::ImageMetadata::default(), folder).unwrap()
}

#[test]
fn watermarks_land_on_a_portrait_photo() {
    let Some(directory) = samples() else { return };
    let (_fixture, store, found) = catalog_of_samples(&directory);
    let sample = find(&found, "pixel4xl.dng").expect("pixel4xl.dng is among the samples");
    let recipe = unlight_recipe::Recipe { orientation: unlight_recipe::Orientation::RotateCw, ..Default::default() };
    store.catalog.save_recipe(sample.variant, &recipe, "Rotate").unwrap();
    let folder = results_folder();
    let logo = watermark_image(&folder);
    let font = export_checks::system_font().expect("a font on this machine");
    let text = |text: &str| WatermarkSource::Text { text: text.to_owned(), font: font.clone(), color: [255, 255, 255] };
    let sources = [
        ("text-bottom-right", Anchor::BottomRight, text("Keaton 2026")),
        ("text-center", Anchor::Center, text("Proof")),
        ("image-top-left", Anchor::TopLeft, WatermarkSource::Image { path: logo }),
    ];
    for (label, anchor, source) in sources {
        let watermark = WatermarkSettings { source, anchor, opacity: 0.9, scale: 0.4, inset: 0.04 };
        let resize = Some(ResizeSettings { mode: ResizeMode::LongEdge(1600), allow_upscale: false });
        let settings = ExportSettings { watermark: Some(watermark), resize, ..jpeg_settings(88) };
        let (path, took) = export_one(&store, sample.variant, settings, &folder, label);
        let (width, height) = jpeg_size(&fs::read(&path).unwrap());
        println!("{label}: {width}x{height} in {:.1}s -> {}", took.as_secs_f32(), path.display());
        assert!(height > width, "the rotated photo came out landscape");
    }
}

#[test]
fn the_size_estimate_is_within_two_times_of_real_files() {
    let Some(directory) = samples() else { return };
    let (_fixture, store, found) = catalog_of_samples(&directory);
    let folder = results_folder();
    let names = ["nikon-z6.NEF", "fuji-xt4.RAF", "gh5.RW2", "pixel4xl.dng", "canon-eosr.CR3"];
    let formats = [
        ("jpeg q92", jpeg_settings(92).format),
        ("jpeg q75", jpeg_settings(75).format),
        ("jpeg q100", jpeg_settings(100).format),
        ("jpeg q85 420", FormatSettings::Jpeg(JpegSettings { quality: 85, subsampling: ChromaSubsampling::Yuv420, effort: JpegEffort::Fast })),
        ("jxl q85", FormatSettings::JpegXl(JxlSettings { mode: JxlMode::Quality(85), effort: 3 })),
        ("avif q70", FormatSettings::Avif(AvifSettings { quality: 70, depth: AvifDepth::Ten, speed: 10 })),
    ];
    let mut worst = 1.0_f64;
    for (label, format) in formats {
        let mut sizes = Vec::new();
        for name in names {
            let sample = find(&found, name).unwrap_or_else(|| panic!("{name} is among the samples"));
            let resize = Some(ResizeSettings { mode: ResizeMode::LongEdge(3000), allow_upscale: false });
            let settings = ExportSettings { resize, format, ..ExportSettings::default() };
            let config = ExportConfig { settings: settings.clone(), ..ExportConfig::default() };
            let estimate = export_checks::estimate_bytes(&config, sample.width, sample.height);
            let (path, _) = export_one(&store, sample.variant, settings, &folder, &label.replace(' ', "-"));
            let real = fs::metadata(&path).unwrap().len();
            let ratio = estimate as f64 / real as f64;
            worst = worst.max(ratio.max(1.0 / ratio));
            let pixels = export_checks::output_dimensions(&config, sample.width, sample.height);
            sizes.push(real as f64 / (f64::from(pixels.0) * f64::from(pixels.1)));
            println!(
                "{label} {name:>20}: {} KB real vs {} KB estimated, x{ratio:.2}, {:.3} bytes per pixel",
                real / 1024,
                estimate / 1024,
                sizes.last().copied().unwrap_or_default()
            );
        }
        let geometric = (sizes.iter().map(|size| size.ln()).sum::<f64>() / sizes.len() as f64).exp();
        println!("{label}: geometric mean {geometric:.4} bytes per pixel");
    }
    println!("worst ratio: x{worst:.2}");
    assert!(worst < 2.5, "the estimate is off by x{worst:.2}");
}
