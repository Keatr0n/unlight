//! Fitting a JPEG under a size limit by searching for the highest quality that does.

use crate::encode::{self, Input, Scan};
use crate::settings::JpegSettings;
use crate::Result;

const LOWEST_QUALITY: u8 = 1;

fn encoded(input: &Input<'_>, settings: JpegSettings, scan: Scan) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    encode::encode_jpeg(input, &settings, scan, &mut bytes)?;
    Ok(bytes)
}

/// The best-looking encoding of at most `limit` bytes, never above the quality asked for. When
/// even the lowest quality is too big, that one is returned, since it is the smallest there is.
///
/// The search encodes in strips where it can, which is several times faster on a big photo. A
/// strip file is a little bigger than a whole one, and at very low quality much bigger, so when
/// the strips can't reach the limit at all the search is run again on whole scans.
pub(crate) fn fit_jpeg(input: &Input<'_>, wanted: JpegSettings, limit: u64) -> Result<Vec<u8>> {
    let strips = search(input, wanted, limit, Scan::Strips)?;
    if strips.len() as u64 <= limit {
        return Ok(strips);
    }
    search(input, wanted, limit, Scan::Whole)
}

fn search(input: &Input<'_>, wanted: JpegSettings, limit: u64, scan: Scan) -> Result<Vec<u8>> {
    let first = encoded(input, wanted, scan)?;
    if first.len() as u64 <= limit || wanted.quality <= LOWEST_QUALITY {
        return Ok(first);
    }
    let (mut low, mut high) = (LOWEST_QUALITY, wanted.quality - 1);
    let mut best: Option<Vec<u8>> = None;
    while low <= high {
        let middle = low + (high - low) / 2;
        let bytes = encoded(input, JpegSettings { quality: middle, ..wanted }, scan)?;
        if bytes.len() as u64 <= limit {
            best = Some(bytes);
            low = middle + 1;
        } else {
            if middle == LOWEST_QUALITY {
                best = best.or(Some(bytes));
                break;
            }
            high = middle - 1;
        }
    }
    match best {
        Some(bytes) => Ok(bytes),
        None => encoded(input, JpegSettings { quality: LOWEST_QUALITY, ..wanted }, scan),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::testing::{embedded, test_image};
    use crate::icc::icc_profile;
    use crate::settings::{ChromaSubsampling, JpegEffort};
    use unlight_color::output::OutputSpace;

    fn settings(quality: u8) -> JpegSettings {
        JpegSettings { quality, subsampling: ChromaSubsampling::Yuv444, effort: JpegEffort::Fast }
    }

    fn fitted(limit: u64, quality: u8) -> Vec<u8> {
        let image = test_image(160, 120, OutputSpace::Srgb);
        let icc = icc_profile(OutputSpace::Srgb).unwrap();
        let metadata = embedded(&image);
        let input = Input { image: &image, icc: &icc, metadata: &metadata };
        fit_jpeg(&input, settings(quality), limit).unwrap()
    }

    #[test]
    fn a_roomy_limit_keeps_the_quality_asked_for() {
        let unlimited = fitted(u64::MAX, 90);
        assert_eq!(fitted(unlimited.len() as u64, 90), unlimited);
    }

    #[test]
    fn a_tight_limit_lowers_quality_until_the_file_fits() {
        let full = fitted(u64::MAX, 95);
        let limit = full.len() as u64 / 2;
        let small = fitted(limit, 95);
        assert!(small.len() as u64 <= limit, "{} > {limit}", small.len());
        assert!(small.len() as u64 > limit / 3, "quality fell further than it had to");
    }

    #[test]
    fn an_impossible_limit_gives_the_smallest_file_there_is() {
        let smallest = fitted(1, 80);
        let lowest = fitted(u64::MAX, 1);
        assert_eq!(smallest, lowest);
    }
}
