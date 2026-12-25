//! Turning the finished pixels to the camera's orientation, spread over all cores.

use rayon::prelude::*;
use unlight_recipe::Orientation;

/// What `Orientation::apply` gives, computed a row at a time in parallel.
pub(crate) fn apply(orientation: Orientation, pixels: Vec<f32>, width: u32, height: u32) -> (Vec<f32>, u32, u32) {
    if orientation.is_normal() {
        return (pixels, width, height);
    }
    let [out_width, out_height] = orientation.display_size([width, height]);
    let (w, h, out_w) = (width as usize, height as usize, out_width as usize);
    let back = orientation.inverse();
    let mut turned = vec![0.0f32; pixels.len()];
    turned.par_chunks_mut(out_w * 3).enumerate().for_each(|(to_y, line)| {
        for (to_x, target) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (x, y) = back.display_pixel(to_x, to_y, out_w, out_height as usize);
            debug_assert!(x < w && y < h);
            let from = (y * w + x) * 3;
            target.copy_from_slice(&pixels[from..from + 3]);
        }
    });
    (turned, out_width, out_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_serial_turn_for_every_orientation() {
        let (width, height) = (7u32, 4u32);
        let pixels: Vec<f32> = (0..width * height * 3).map(|value| value as f32).collect();
        for orientation in Orientation::ALL {
            let expected = orientation.apply(pixels.clone(), width, height);
            let actual = apply(orientation, pixels.clone(), width, height);
            assert_eq!(actual, expected, "{orientation:?}");
        }
    }
}
