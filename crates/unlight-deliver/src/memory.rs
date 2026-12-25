//! How much memory a batch may hold at once. A 100 MP photo is over a gigabyte as RGB floats,
//! so the pipeline counts bytes rather than photos.

const GIB: usize = 1 << 30;
/// The scene in 32-bit floats a few times over, plus the pyramid and the mosaic.
const GPU_BYTES_PER_PIXEL: usize = 48;
const FALLBACK: usize = 4 * GIB;

fn available_bytes() -> Option<usize> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = meminfo.lines().find(|line| line.starts_with("MemAvailable:"))?;
    let kilobytes: usize = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kilobytes * 1024)
}

/// A third of what is free, between 2 and 8 GiB: the GPU shares this memory, and so does the
/// editor.
pub fn default_budget() -> usize {
    available_bytes().map_or(FALLBACK, |free| (free / 3).clamp(2 * GIB, 8 * GIB))
}

/// What one photo holds while it moves through the pipeline: the decoded sensor data, and the
/// RGB floats twice over for the copies the orientation and resize steps make.
pub(crate) fn photo_cost(sensor: [u32; 2], output: [u32; 2]) -> Cost {
    let pixels = |size: [u32; 2]| size[0] as usize * size[1] as usize;
    Cost { sensor: pixels(sensor) * 2, gpu: pixels(sensor) * GPU_BYTES_PER_PIXEL, output: pixels(output) * 12 * 2 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cost {
    pub sensor: usize,
    /// Textures on the device while the photo renders.
    pub gpu: usize,
    pub output: usize,
}

impl Cost {
    /// What the photo takes of system memory.
    pub fn total(self) -> usize {
        self.sensor + self.output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hundred_megapixel_photo_costs_over_two_gigabytes() {
        let cost = photo_cost([11_600, 8_700], [11_600, 8_700]);
        assert!(cost.total() > 2 * GIB, "{}", cost.total());
    }

    #[test]
    fn the_default_budget_is_bounded() {
        let budget = default_budget();
        assert!((2 * GIB..=8 * GIB).contains(&budget));
    }
}
