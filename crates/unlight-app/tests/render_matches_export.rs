//! The picture shown in the library has to be the picture an export makes: same shape, same
//! way up, same colours, whatever the camera's flip and the recipe's turn. A double or a
//! missing orientation shows up here as a large colour difference.

mod support;

use support::{samples, synthetic_raw};
use unlight_app::picture_render::render_picture;
use unlight_catalog::PreviewSize;
use unlight_engine::{Engine, ExportOptions, GpuContext, Precision, Session, export};
use unlight_raw::RawImage;
use unlight_recipe::{Orientation, Recipe};

/// Mean difference, in 8-bit levels, that scaling and the preview's lower resolution may cause.
const TOLERANCE: f32 = 7.0;

fn edited(turn: Orientation) -> Recipe {
    let mut recipe = Recipe::default();
    recipe.basic.exposure = 0.6;
    recipe.basic.contrast = 20.0;
    recipe.crop.left = 0.05;
    recipe.crop.top = 0.1;
    recipe.crop.right = 0.9;
    recipe.crop.bottom = 0.95;
    recipe.orientation = turn;
    recipe
}

/// Averages `pixels` (interleaved RGB, 0 to 1) down to `width` by `height`.
fn shrink(pixels: &[f32], from: [u32; 2], to: [u32; 2]) -> Vec<f32> {
    let [from_w, from_h] = from.map(|side| side as usize);
    let [to_w, to_h] = to.map(|side| side as usize);
    let mut out = Vec::with_capacity(to_w * to_h * 3);
    for y in 0..to_h {
        let (y0, y1) = (y * from_h / to_h, ((y + 1) * from_h / to_h).max(y * from_h / to_h + 1));
        for x in 0..to_w {
            let (x0, x1) = (x * from_w / to_w, ((x + 1) * from_w / to_w).max(x * from_w / to_w + 1));
            let mut sum = [0.0; 3];
            for row in y0..y1.min(from_h) {
                for col in x0..x1.min(from_w) {
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += pixels[(row * from_w + col) * 3 + channel];
                    }
                }
            }
            let count = ((y1.min(from_h) - y0) * (x1.min(from_w) - x0)) as f32;
            out.extend(sum.map(|total| total / count));
        }
    }
    out
}

fn check(context: &std::sync::Arc<GpuContext>, raw: &RawImage, recipe: &Recipe, name: &str) {
    let engine = Engine::new(context.clone(), Precision::F16).expect("engine");
    let mut session = Session::open(engine, raw, recipe).expect("session");
    let flip = raw.metadata.orientation;
    let picture = render_picture(&mut session, recipe, PreviewSize::Grid, flip).expect("the picture");

    let exported = export(raw, &recipe.effective(), &ExportOptions::default()).expect("the export");
    let way_up = Orientation::from_libraw(flip).then(recipe.orientation);
    let (pixels, width, height) = way_up.apply(exported.pixels, exported.width, exported.height);

    let scale = picture.width.max(picture.height) as f32 / width.max(height) as f32;
    let expected = [width, height].map(|side| (side as f32 * scale).round());
    assert!(
        (picture.width as f32 - expected[0]).abs() <= 1.0 && (picture.height as f32 - expected[1]).abs() <= 1.0,
        "{name}: the picture is {}x{} but the export is {width}x{height}",
        picture.width,
        picture.height
    );
    let small = shrink(&pixels, [width, height], [picture.width, picture.height]);
    let mut total = 0.0;
    for (index, value) in small.iter().enumerate() {
        let shown = f32::from(picture.pixels[index / 3 * 4 + index % 3]);
        total += (shown - value.clamp(0.0, 1.0) * 255.0).abs();
    }
    let mean = total / small.len() as f32;
    assert!(mean < TOLERANCE, "{name}: the picture differs from the export by {mean:.1} levels");
}

/// A gradient with a bright block in the top left corner, so every way up looks different.
fn marked_raw(flip: i32) -> RawImage {
    let mut raw = synthetic_raw(640, 480, flip, [1.0, 0.8, 0.6]);
    for y in 0..180 {
        for x in 0..240 {
            raw.samples[y * raw.width as usize + x] = 16000;
        }
    }
    raw
}

#[test]
fn pictures_match_exports_for_every_camera_flip_and_recipe_turn() {
    let context = GpuContext::new().expect("no Vulkan device for the tests");
    for flip in 0..8 {
        let raw = marked_raw(flip);
        for turn in [Orientation::Normal, Orientation::RotateCw, Orientation::MirrorX] {
            check(&context, &raw, &edited(turn), &format!("flip {flip}, turn {turn:?}"));
        }
    }
}

#[test]
fn pictures_match_exports_on_real_raws() {
    let Some(directory) = samples() else {
        eprintln!("no UNLIGHT_SAMPLES, skipping");
        return;
    };
    let context = GpuContext::new().expect("no Vulkan device for the tests");
    for name in ["pixel4xl.dng", "gh5.RW2", "canon-5d4.CR2"] {
        let Ok(raw) = unlight_raw::load(&directory.join(name)) else {
            continue;
        };
        println!("{name}: {}x{}, flip {}", raw.width, raw.height, raw.metadata.orientation);
        for turn in [Orientation::Normal, Orientation::RotateCw] {
            check(&context, &raw, &edited(turn), &format!("{name}, turn {turn:?}"));
        }
    }
}
