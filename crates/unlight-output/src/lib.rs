//! Turns a finished image into a file: resize, output sharpening, watermark, colour profile,
//! metadata and encoding, ending in an atomic write.

mod atomic;
mod encode;
mod error;
mod exif;
mod ffi;
mod filename;
mod icc;
mod image;
mod metadata;
mod proof;
mod resize;
mod settings;
mod sharpen;
mod size_limit;
mod user_presets;
mod watermark;
mod xmp;

pub use atomic::CollisionPolicy;
pub use error::{Error, Result};
pub use icc::icc_profile;
pub use image::Image;
pub use metadata::{CaptureTime, GpsPosition, ImageMetadata, MetadataPolicy, MetadataSettings};
pub use proof::{bake_proof, proof_profile_name, read_proof_profile};
pub use filename::{TOKENS as FILENAME_TOKENS, render as render_name, validate as validate_template};
pub use resize::{Fit, ResizeMode, ResizeSettings, output_size};
pub use settings::{
    AvifDepth, AvifSettings, BitDepth, ChromaSubsampling, ExportPreset, ExportSettings,
    FormatSettings, JpegEffort, JpegSettings, JxlMode, JxlSettings, PngSettings, TiffCompression,
    TiffSettings,
};
pub use sharpen::{OutputSharpening, SharpenAmount, SharpenMedia};
pub use unlight_color::output::OutputSpace;
pub use user_presets::user_presets;
pub use watermark::{Anchor, WatermarkSettings, WatermarkSource};

use metadata::Embedded;
use std::path::{Path, PathBuf};

fn render<'a>(image: &'a Image<'_>, settings: &ExportSettings) -> Result<Image<'a>> {
    let plan = settings
        .resize
        .as_ref()
        .and_then(|resize| resize::plan(image.width(), image.height(), resize));
    let mut output = match plan {
        Some(plan) => resize::resize(image, &plan)?,
        None => image.view(),
    };
    if let Some(sharpening) = settings.sharpening {
        sharpen::sharpen(&mut output, sharpening);
    }
    if let Some(watermark) = &settings.watermark {
        watermark::apply(&mut output, watermark)?;
    }
    Ok(output)
}

/// An image that is encoded and on disk under a temporary name. Publishing it takes the final
/// name, so a batch that encodes in parallel can still hand out names in a fixed order.
pub struct PendingImage(atomic::Staged);

impl PendingImage {
    /// Gives the file its final name and returns where it landed. With
    /// [`CollisionPolicy::Skip`] an existing file gives [`Error::Skipped`] and the work is
    /// discarded.
    pub fn publish(self) -> Result<PathBuf> {
        self.0.publish()
    }

    /// Like [`publish`](Self::publish), after `check` has looked at the folder, the name
    /// without its extension and the extension, now that every earlier photo has its name. It
    /// may answer with another name, which then takes the first free number after it.
    pub fn publish_checked(self, check: impl FnOnce(&Path, &str, &str) -> Option<String>) -> Result<PathBuf> {
        self.0.publish_checked(check)
    }
}

/// Runs the whole export for one image except for taking the final name.
///
/// With [`CollisionPolicy::Skip`], an existing file gives [`Error::Skipped`] and no work is
/// done.
pub fn encode_image(
    image: &Image<'_>,
    settings: &ExportSettings,
    metadata: &ImageMetadata,
    destination_dir: &Path,
) -> Result<PendingImage> {
    settings.validate()?;
    if image.space() != settings.color_space {
        return Err(Error::ColorSpaceMismatch {
            image: image.space().name(),
            settings: settings.color_space.name(),
        });
    }
    let with_ppi;
    let metadata = if settings.ppi.is_some() {
        with_ppi = ImageMetadata {
            ppi: settings.ppi,
            ..metadata.clone()
        };
        &with_ppi
    } else {
        metadata
    };
    let stem = filename::render(&settings.filename_template, metadata)?;
    let destination = atomic::Destination {
        directory: destination_dir,
        stem: &stem,
        extension: settings.format.extension(),
        collision: settings.collision,
    };
    destination.check_skip()?;

    let rendered = render(image, settings)?;
    let icc = icc_profile(rendered.space())?;
    let embedded = Embedded::new(
        metadata,
        settings.metadata,
        [rendered.width(), rendered.height()],
        rendered.space(),
    );
    let input = encode::Input {
        image: &rendered,
        icc: &icc,
        metadata: &embedded,
    };
    let staged = match (&settings.format, settings.max_file_kb) {
        (FormatSettings::Jpeg(jpeg), Some(kilobytes)) => {
            let limit = u64::from(kilobytes) * 1024;
            let bytes = size_limit::fit_jpeg(&input, *jpeg, limit)?;
            destination.stage(|out| {
                out.write_all(&bytes)
                    .map_err(|error| Error::Io { path: destination_dir.to_owned(), source: error })
            })
        }
        _ => destination.stage(|out| encode::encode(&input, &settings.format, out)),
    };
    staged.map(PendingImage)
}

/// Runs the whole export for one image and returns where the file landed.
///
/// With [`CollisionPolicy::Skip`], an existing file gives [`Error::Skipped`] and no work is
/// done. Nothing appears under the final name until the file is complete.
pub fn write_image(
    image: &Image<'_>,
    settings: &ExportSettings,
    metadata: &ImageMetadata,
    destination_dir: &Path,
) -> Result<PathBuf> {
    encode_image(image, settings, metadata, destination_dir)?.publish()
}
