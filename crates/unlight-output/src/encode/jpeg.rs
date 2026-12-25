use super::{Input, failure};
use crate::image::quantize_u8;
use crate::metadata::Embedded;
use crate::settings::{ChromaSubsampling, JpegEffort, JpegSettings};
use crate::{Error, Result};
use mozjpeg::{ColorSpace, Compress, Marker};
use rayon::prelude::*;
use std::any::Any;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};

const FORMAT: &str = "JPEG";
const EXIF_PREFIX: &[u8] = b"Exif\0\0";
const XMP_PREFIX: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// Followed by the 1-based chunk number and the chunk count. Our profiles need one chunk.
const ICC_PREFIX: &[u8] = b"ICC_PROFILE\0\x01\x01";
/// A marker's 16-bit length field counts its own two bytes.
const MAX_SEGMENT_PAYLOAD: usize = 65533;

fn segment(kind: &'static str, prefix: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    let size = prefix.len() + body.len();
    if size > MAX_SEGMENT_PAYLOAD {
        return Err(Error::MetadataTooLarge {
            kind,
            format: FORMAT,
            size,
        });
    }
    Ok([prefix, body].concat())
}

fn metadata_segments(metadata: &Embedded) -> Result<Vec<Vec<u8>>> {
    let mut segments = Vec::new();
    if let Some(exif) = metadata.exif_bytes() {
        segments.push(segment("EXIF", EXIF_PREFIX, &exif)?);
    }
    if let Some(xmp) = &metadata.xmp {
        segments.push(segment("XMP", XMP_PREFIX, xmp.as_bytes())?);
    }
    Ok(segments)
}

fn chroma_pixel_sizes(subsampling: ChromaSubsampling) -> ((u8, u8), (u8, u8)) {
    match subsampling {
        ChromaSubsampling::Yuv444 => ((1, 1), (1, 1)),
        ChromaSubsampling::Yuv420 => ((2, 2), (2, 2)),
    }
}

fn configure(settings: &JpegSettings, width: usize, height: usize, optimize_coding: bool) -> Compress {
    let mut compress = Compress::new(ColorSpace::JCS_EXT_RGB);
    if settings.effort == JpegEffort::Fast {
        compress.set_fastest_defaults();
        compress.set_optimize_coding(optimize_coding);
    }
    compress.set_size(width, height);
    compress.set_quality(f32::from(settings.quality));
    let (cb, cr) = chroma_pixel_sizes(settings.subsampling);
    compress.set_chroma_sampling_pixel_sizes(cb, cr);
    compress
}

fn compress(
    input: &Input<'_>,
    settings: &JpegSettings,
    rgb: &[u8],
    segments: &[Vec<u8>],
    icc_segment: &[u8],
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let compress = configure(settings, input.image.width() as usize, input.image.height() as usize, true);
    let mut started = compress.start_compress(out)?;
    for payload in segments {
        started.write_marker(Marker::APP(1), payload);
    }
    started.write_marker(Marker::APP(2), icc_segment);
    started.write_scanlines(rgb)?;
    started.finish().map(drop)
}

/// Below this a single thread is quick enough, and the file keeps its optimised tables.
const STRIP_MIN_PIXELS: usize = 4_000_000;
const MAX_RESTART_INTERVAL: usize = 65_535;
const SOS: u8 = 0xDA;
const SOF0: u8 = 0xC0;
/// What libjpeg writes instead of SOF0 once a quantisation table needs 16 bits, which happens
/// below quality 24. The scan inside is coded the same way.
const SOF1: u8 = 0xC1;
const EOI: [u8; 2] = [0xFF, 0xD9];

/// Rows per strip when the image is encoded in parallel strips, or `None` to encode it whole.
///
/// Fast encodes use a baseline scan, which is the only kind that can be cut into independently
/// coded pieces joined by restart markers. A strip is a whole number of MCU rows, so that its
/// blocks are exactly the ones the whole image would have had, and short enough that one strip
/// is a restart interval the format can express.
fn strip_rows(settings: &JpegSettings, width: usize, height: usize, threads: usize) -> Option<usize> {
    if settings.effort != JpegEffort::Fast || width * height < STRIP_MIN_PIXELS {
        return None;
    }
    let mcu = match settings.subsampling {
        ChromaSubsampling::Yuv444 => 8,
        ChromaSubsampling::Yuv420 => 16,
    };
    let per_row = width.div_ceil(mcu);
    let most = (MAX_RESTART_INTERVAL / per_row) * mcu;
    let wanted = height.div_ceil(threads * 2).next_multiple_of(mcu);
    let rows = wanted.min(most);
    (rows >= mcu && rows < height).then_some(rows)
}

/// Where the scan starts in a finished JPEG and where its frame and scan headers are.
struct Layout {
    frame_height_at: usize,
    scan_header_at: usize,
    scan_data_at: usize,
}

fn layout(jpeg: &[u8]) -> Option<Layout> {
    let (mut at, mut frame_height_at) = (2, None);
    while *jpeg.get(at)? == 0xFF {
        let marker = *jpeg.get(at + 1)?;
        let length = usize::from(u16::from_be_bytes([*jpeg.get(at + 2)?, *jpeg.get(at + 3)?]));
        if marker == SOF0 || marker == SOF1 {
            frame_height_at = Some(at + 5);
        }
        if marker == SOS {
            return Some(Layout {
                frame_height_at: frame_height_at?,
                scan_header_at: at,
                scan_data_at: at + 2 + length,
            });
        }
        at += 2 + length;
    }
    None
}

fn encode_strip(
    settings: &JpegSettings,
    rgb: &[u8],
    width: usize,
    rows: std::ops::Range<usize>,
    first: Option<(&[Vec<u8>], &[u8])>,
) -> std::io::Result<Vec<u8>> {
    let compress = configure(settings, width, rows.len(), false);
    let mut started = compress.start_compress(Vec::new())?;
    if let Some((segments, icc_segment)) = first {
        for payload in segments {
            started.write_marker(Marker::APP(1), payload);
        }
        started.write_marker(Marker::APP(2), icc_segment);
    }
    started.write_scanlines(&rgb[rows.start * width * 3..rows.end * width * 3])?;
    started.finish()
}

fn malformed() -> std::io::Error {
    std::io::Error::other("the encoder produced a JPEG that couldn't be joined")
}

/// Encodes strips on all cores and joins them into one scan with restart markers between. A
/// decoder gets exactly the pixels a single pass would have given: the same blocks, the same
/// quantisation, and the DC prediction starts afresh at each strip just as a restart makes it.
fn compress_in_strips(
    settings: &JpegSettings,
    rgb: &[u8],
    [width, height]: [usize; 2],
    rows_per_strip: usize,
    segments: &[Vec<u8>],
    icc_segment: &[u8],
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let strips = height.div_ceil(rows_per_strip);
    let pieces: Vec<Vec<u8>> = (0..strips)
        .into_par_iter()
        .map(|index| {
            let rows = index * rows_per_strip..((index + 1) * rows_per_strip).min(height);
            let first = (index == 0).then_some((segments, icc_segment));
            encode_strip(settings, rgb, width, rows, first)
        })
        .collect::<std::io::Result<_>>()?;

    let mcu = if settings.subsampling == ChromaSubsampling::Yuv420 { 16 } else { 8 };
    let interval = u16::try_from(width.div_ceil(mcu) * (rows_per_strip / mcu)).map_err(|_| malformed())?;
    let first = pieces.first().ok_or_else(malformed)?;
    let head = layout(first).ok_or_else(malformed)?;
    let mut header = first[..head.scan_data_at].to_vec();
    let frame_height = u16::try_from(height).map_err(|_| malformed())?;
    header[head.frame_height_at..head.frame_height_at + 2].copy_from_slice(&frame_height.to_be_bytes());
    let restart = [&[0xFF, 0xDD, 0x00, 0x04][..], &interval.to_be_bytes()].concat();
    header.splice(head.scan_header_at..head.scan_header_at, restart);
    out.write_all(&header)?;

    for (index, piece) in pieces.iter().enumerate() {
        let start = if index == 0 { head.scan_data_at } else { layout(piece).ok_or_else(malformed)?.scan_data_at };
        let data = piece.strip_suffix(&EOI).ok_or_else(malformed)?;
        out.write_all(data.get(start..).ok_or_else(malformed)?)?;
        if index + 1 < pieces.len() {
            out.write_all(&[0xFF, 0xD0 + (index % 8) as u8])?;
        }
    }
    out.write_all(&EOI)
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("mozjpeg failed")
}

pub(super) fn encode(
    input: &Input<'_>,
    settings: &JpegSettings,
    out: &mut dyn Write,
) -> Result<()> {
    encode_as(input, settings, Scan::Strips, out)
}

/// How the scan is laid out in the file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scan {
    /// In parallel strips when the image is big enough and the effort is Fast.
    Strips,
    /// One scan with Huffman tables fitted to the picture: slower, and at low quality much
    /// smaller than the fixed tables the strips share.
    Whole,
}

pub(crate) fn encode_as(
    input: &Input<'_>,
    settings: &JpegSettings,
    scan: Scan,
    out: &mut dyn Write,
) -> Result<()> {
    let segments = metadata_segments(input.metadata)?;
    // Not `write_icc_profile`: it numbers chunks from 0, and readers like libjpeg's own
    // `jpeg_read_icc_profile` then treat the profile as corrupt and ignore it.
    let icc_segment = segment("ICC", ICC_PREFIX, input.icc)?;
    let rgb = quantize_u8(input.image.pixels());
    // mozjpeg reports errors by unwinding through its C frames.
    let size = [input.image.width() as usize, input.image.height() as usize];
    let rows = (scan == Scan::Strips)
        .then(|| strip_rows(settings, size[0], size[1], rayon::current_num_threads()))
        .flatten();
    let run = || match rows {
        Some(rows) => compress_in_strips(settings, &rgb, size, rows, &segments, &icc_segment, out),
        None => compress(input, settings, &rgb, &segments, &icc_segment, out),
    };
    panic::catch_unwind(AssertUnwindSafe(run))
        .map_err(|payload| failure(FORMAT)(&panic_message(payload.as_ref())))?
        .map_err(|error| failure(FORMAT)(&error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Image;
    use crate::encode::testing::{embedded, psnr, test_image};
    use crate::icc::icc_profile;
    use std::io::Cursor;
    use unlight_color::output::OutputSpace;
    use zune_core::bytestream::ZCursor;
    use zune_core::colorspace::ColorSpace as ZuneColorSpace;
    use zune_core::options::DecoderOptions;
    use zune_jpeg::JpegDecoder;

    const fn settings(quality: u8, subsampling: ChromaSubsampling) -> JpegSettings {
        JpegSettings {
            quality,
            subsampling,
            effort: JpegEffort::Fast,
        }
    }

    fn encoded(space: OutputSpace, settings: &JpegSettings) -> (Vec<u8>, Vec<f32>) {
        let image = test_image(96, 64, space);
        let icc = icc_profile(space).unwrap();
        let metadata = embedded(&image);
        let input = Input {
            image: &image,
            icc: &icc,
            metadata: &metadata,
        };
        let mut bytes = Vec::new();
        encode(&input, settings, &mut bytes).unwrap();
        (bytes, image.pixels().to_vec())
    }

    fn decoder(bytes: &[u8]) -> JpegDecoder<ZCursor<&[u8]>> {
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ZuneColorSpace::RGB);
        JpegDecoder::new_with_options(ZCursor::new(bytes), options)
    }

    fn decoded(bytes: &[u8]) -> Vec<f32> {
        let rgb = decoder(bytes).decode().unwrap();
        rgb.iter().map(|&value| f32::from(value) / 255.0).collect()
    }

    fn chroma_sampling(bytes: &[u8]) -> u8 {
        let start = bytes
            .windows(2)
            .position(|pair| pair == [0xFF, 0xC0] || pair == [0xFF, 0xC2])
            .expect("no frame header");
        bytes[start + 11]
    }

    fn whole_and_in_strips(subsampling: ChromaSubsampling, rows: usize) -> (Vec<u8>, Vec<u8>) {
        let image = test_image(300, 203, OutputSpace::Srgb);
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = embedded(&image);
        let input = Input { image: &image, icc: &icc, metadata: &metadata };
        let segments = metadata_segments(&metadata).unwrap();
        let icc_segment = segment("ICC", ICC_PREFIX, &icc).unwrap();
        let rgb = quantize_u8(image.pixels());
        let settings = settings(92, subsampling);
        let mut whole = Vec::new();
        compress(&input, &settings, &rgb, &segments, &icc_segment, &mut whole).unwrap();
        let mut strips = Vec::new();
        compress_in_strips(&settings, &rgb, [300, 203], rows, &segments, &icc_segment, &mut strips).unwrap();
        (whole, strips)
    }

    #[test]
    fn strips_decode_to_exactly_what_one_pass_gives() {
        for (subsampling, rows) in [(ChromaSubsampling::Yuv444, 24), (ChromaSubsampling::Yuv420, 32)] {
            let (whole, strips) = whole_and_in_strips(subsampling, rows);
            assert_eq!(decoded(&strips), decoded(&whole), "{subsampling:?}");
        }
    }

    #[test]
    fn strips_keep_the_size_the_metadata_and_the_profile() {
        let (_, strips) = whole_and_in_strips(ChromaSubsampling::Yuv420, 48);
        let mut decoder = decoder(&strips);
        decoder.decode_headers().unwrap();
        assert_eq!(decoder.dimensions(), Some((300, 203)));
        assert_eq!(decoder.icc_profile().unwrap(), icc_profile(OutputSpace::Srgb).unwrap());
        assert!(decoder.xmp().is_some());
        let fields = exif::Reader::new().read_from_container(&mut Cursor::new(&strips)).unwrap();
        assert!(fields.get_field(exif::Tag::Model, exif::In::PRIMARY).is_some());
    }

    #[test]
    fn small_and_smallest_encodes_stay_whole_and_big_ones_are_cut_into_expressible_strips() {
        let fast = settings(92, ChromaSubsampling::Yuv444);
        assert_eq!(strip_rows(&fast, 1000, 1000, 8), None);
        let smallest = JpegSettings { effort: JpegEffort::Smallest, ..fast };
        assert_eq!(strip_rows(&smallest, 9000, 7000, 8), None);
        for (subsampling, mcu) in [(ChromaSubsampling::Yuv444, 8), (ChromaSubsampling::Yuv420, 16)] {
            let settings = JpegSettings { subsampling, ..fast };
            for width in [4000, 11_600, 20_000] {
                let rows = strip_rows(&settings, width, 8000, 24).unwrap();
                assert_eq!(rows % mcu, 0);
                assert!(width.div_ceil(mcu) * (rows / mcu) <= MAX_RESTART_INTERVAL, "{width}");
            }
        }
    }

    #[test]
    fn round_trips_close_to_the_source() {
        for subsampling in [ChromaSubsampling::Yuv444, ChromaSubsampling::Yuv420] {
            let (bytes, source) = encoded(OutputSpace::Srgb, &settings(95, subsampling));
            let quality = psnr(&source, &decoded(&bytes));
            assert!(
                quality > 38.0,
                "{subsampling:?} reached only {quality:.1} dB"
            );
        }
    }

    #[test]
    fn smallest_effort_also_round_trips_and_is_smaller() {
        let fast = JpegSettings {
            quality: 85,
            ..settings(85, ChromaSubsampling::Yuv444)
        };
        let smallest = JpegSettings {
            effort: JpegEffort::Smallest,
            ..fast
        };
        let (fast_bytes, source) = encoded(OutputSpace::Srgb, &fast);
        let (small_bytes, _) = encoded(OutputSpace::Srgb, &smallest);
        assert!(small_bytes.len() < fast_bytes.len());
        assert!(psnr(&source, &decoded(&small_bytes)) > 33.0);
    }

    #[test]
    fn subsampling_lands_in_the_frame_header() {
        let (full, _) = encoded(OutputSpace::Srgb, &settings(90, ChromaSubsampling::Yuv444));
        let (half, _) = encoded(OutputSpace::Srgb, &settings(90, ChromaSubsampling::Yuv420));
        assert_eq!(chroma_sampling(&full), 0x11);
        assert_eq!(chroma_sampling(&half), 0x22);
        assert!(half.len() < full.len());
    }

    #[test]
    fn quality_changes_size_and_accuracy() {
        let (low, source) = encoded(OutputSpace::Srgb, &settings(30, ChromaSubsampling::Yuv444));
        let (high, _) = encoded(OutputSpace::Srgb, &settings(98, ChromaSubsampling::Yuv444));
        assert!(low.len() < high.len());
        assert!(psnr(&source, &decoded(&low)) < psnr(&source, &decoded(&high)));
    }

    #[test]
    fn the_extremes_of_quality_work() {
        for quality in [0, 1, 100] {
            let (bytes, _) = encoded(
                OutputSpace::Srgb,
                &settings(quality, ChromaSubsampling::Yuv444),
            );
            assert!(!decoded(&bytes).is_empty());
        }
    }

    #[test]
    fn embeds_the_exact_icc_profile_for_every_space() {
        for space in OutputSpace::ALL {
            let (bytes, _) = encoded(space, &settings(80, ChromaSubsampling::Yuv444));
            let mut decoder = decoder(&bytes);
            decoder.decode_headers().unwrap();
            let embedded = decoder.icc_profile().expect("no ICC profile");
            assert_eq!(embedded, icc_profile(space).unwrap(), "{space:?}");
            assert!(lcms2::Profile::new_icc(&embedded).is_ok());
        }
    }

    #[test]
    fn icc_chunks_are_numbered_from_one() {
        let (bytes, _) = encoded(OutputSpace::Srgb, &settings(80, ChromaSubsampling::Yuv444));
        let start = bytes
            .windows(12)
            .position(|window| window == b"ICC_PROFILE\0")
            .unwrap();
        assert_eq!(&bytes[start + 12..start + 14], [1, 1]);
    }

    #[test]
    fn embeds_exif_and_xmp() {
        let (bytes, _) = encoded(OutputSpace::Srgb, &settings(80, ChromaSubsampling::Yuv444));
        let fields = exif::Reader::new()
            .read_from_container(&mut Cursor::new(&bytes))
            .unwrap();
        let model = fields
            .get_field(exif::Tag::Model, exif::In::PRIMARY)
            .unwrap();
        assert_eq!(model.display_value().to_string(), "\"ILCE-7RM5\"");

        let mut decoder = decoder(&bytes);
        decoder.decode_headers().unwrap();
        let xmp = decoder.xmp().expect("no XMP");
        assert!(String::from_utf8_lossy(xmp).contains("© 2026 Jane Doe"));
    }

    #[test]
    fn writes_no_metadata_segments_when_there_is_none() {
        let image = test_image(16, 16, OutputSpace::Srgb);
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = Embedded::default();
        let input = Input {
            image: &image,
            icc: &icc,
            metadata: &metadata,
        };
        let mut bytes = Vec::new();
        encode(&input, &settings(80, ChromaSubsampling::Yuv444), &mut bytes).unwrap();
        assert!(!bytes.windows(4).any(|window| window == b"Exif"));
        assert!(!bytes.windows(9).any(|window| window == b"ns.adobe."));
    }

    #[test]
    fn oversized_metadata_is_an_error_rather_than_a_corrupt_file() {
        let image = test_image(16, 16, OutputSpace::Srgb);
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = Embedded {
            exif: None,
            xmp: Some("x".repeat(70_000)),
        };
        let input = Input {
            image: &image,
            icc: &icc,
            metadata: &metadata,
        };
        let error = encode(
            &input,
            &settings(80, ChromaSubsampling::Yuv444),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(
            matches!(error, Error::MetadataTooLarge { kind: "XMP", .. }),
            "{error}"
        );
    }

    #[test]
    fn dimensions_past_the_format_limit_are_an_error_rather_than_a_crash() {
        let image = Image::new(70_000, 1, OutputSpace::Srgb, vec![0.5; 210_000]).unwrap();
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = Embedded::default();
        let input = Input {
            image: &image,
            icc: &icc,
            metadata: &metadata,
        };
        let result = encode(
            &input,
            &settings(80, ChromaSubsampling::Yuv444),
            &mut Vec::new(),
        );
        assert!(
            matches!(result, Err(Error::Encode { format: "JPEG", .. })),
            "{result:?}"
        );
    }

    #[test]
    fn a_full_disk_is_an_error_rather_than_a_crash() {
        struct FullDisk;
        impl Write for FullDisk {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let image = test_image(256, 256, OutputSpace::Srgb);
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = Embedded::default();
        let input = Input {
            image: &image,
            icc: &icc,
            metadata: &metadata,
        };
        let result = encode(
            &input,
            &settings(100, ChromaSubsampling::Yuv444),
            &mut FullDisk,
        );
        assert!(
            matches!(result, Err(Error::Encode { format: "JPEG", .. })),
            "{result:?}"
        );
    }

    #[test]
    fn strips_join_at_every_quality_including_those_with_sixteen_bit_tables() {
        let image = test_image(300, 203, OutputSpace::Srgb);
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = embedded(&image);
        let segments = metadata_segments(&metadata).unwrap();
        let icc_segment = segment("ICC", ICC_PREFIX, &icc).unwrap();
        let rgb = quantize_u8(image.pixels());
        let mut failed = Vec::new();
        for quality in 0..=100 {
            let mut strips = Vec::new();
            let settings = settings(quality, ChromaSubsampling::Yuv444);
            if compress_in_strips(&settings, &rgb, [300, 203], 40, &segments, &icc_segment, &mut strips).is_err() {
                failed.push(quality);
            }
        }
        assert!(failed.is_empty(), "qualities that failed to join: {failed:?}");
    }
}
