//! The Masks tool on photos that are rotated, flipped, straightened and cropped: what the
//! pointer does lands in the recipe, and what that renders shows under the pointer.

mod support;

use eframe::egui::{Event, Key, Modifiers, Pos2, pos2, vec2};
use support::{TestApp, drag, editing_raw, let_settle, recipe, synthetic_raw};
use unlight_app::{
    action::Action,
    state::{
        Tool,
        edit::Step,
        local::MaskKind,
    },
};
use unlight_recipe::{Crop, MaskShape, Orientation};

struct Case {
    name: &'static str,
    exif: i32,
    orientation: Orientation,
    crop: Crop,
}

fn cases() -> Vec<Case> {
    let framed = Crop { left: 0.1, top: 0.15, right: 0.85, bottom: 0.9, angle: 0.0 };
    let straightened = Crop { angle: 7.0, ..framed };
    vec![
        Case { name: "turned by the file", exif: 6, orientation: Orientation::Normal, crop: Crop::default() },
        Case { name: "flipped", exif: 0, orientation: Orientation::MirrorX, crop: Crop::default() },
        Case { name: "cropped", exif: 0, orientation: Orientation::Normal, crop: framed },
        Case { name: "straightened and cropped", exif: 0, orientation: Orientation::Normal, crop: straightened },
        Case { name: "everything", exif: 5, orientation: Orientation::RotateCw, crop: straightened },
    ]
}

fn open(case: &Case) -> TestApp {
    let mut harness = editing_raw(&synthetic_raw(600, 400, case.exif, [1.0; 3]), 2);
    if let Some(edit) = harness.state_mut().state.edit_mut() {
        edit.recipe.orientation = case.orientation;
        edit.recipe.crop = case.crop;
        edit.note("Setup", "", Step::New);
    }
    harness.state_mut().state.apply(Action::ToggleTool(Tool::Masks));
    let_settle(&mut harness);
    harness
}

fn photo(harness: &TestApp) -> eframe::egui::Rect {
    harness.state().viewport.photo_rect.expect("photo on screen")
}

fn on_photo(harness: &TestApp, x: f32, y: f32) -> Pos2 {
    let rect = photo(harness);
    pos2(rect.left() + rect.width() * x, rect.top() + rect.height() * y)
}

#[derive(PartialEq)]
struct Frame {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Frame {
    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * self.width + x) * 4) as usize;
        [self.data[at], self.data[at + 1], self.data[at + 2]]
    }
}

fn capture(harness: &mut TestApp) -> Frame {
    let image = harness.render().expect("render");
    Frame { width: image.width(), height: image.height(), data: image.into_raw() }
}

/// The frame once it has stopped changing, so that renders in flight have landed.
fn stable_frame(harness: &mut TestApp) -> Frame {
    let mut last = capture(harness);
    for _ in 0..120 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let next = capture(harness);
        if next == last {
            return next;
        }
        last = next;
    }
    last
}

fn set_amount(harness: &mut TestApp, amount: f32) {
    if let Some(edit) = harness.state_mut().state.edit_mut() {
        for mask in &mut edit.recipe.masks {
            mask.amount = amount;
        }
        edit.note("Amount", "", Step::New);
    }
}

/// How much the mask changed each pixel of the photo: the frame with it, less the frame with
/// its amount at nothing.
struct Change {
    values: Vec<f32>,
}

impl Change {
    fn measure(harness: &mut TestApp) -> Self {
        set_amount(harness, 1.0);
        let on = stable_frame(harness);
        set_amount(harness, 0.0);
        let off = stable_frame(harness);
        set_amount(harness, 1.0);
        let rect = photo(harness);
        let (width, height) = (on.width, on.height);
        let mut values = vec![0.0; (width * height) as usize];
        for y in 0..height {
            for x in 0..width {
                if !rect.shrink(2.0).contains(pos2(x as f32, y as f32)) {
                    continue;
                }
                let (a, b) = (on.pixel(x, y), off.pixel(x, y));
                let diff: i32 = (0..3).map(|channel| (i32::from(a[channel]) - i32::from(b[channel])).abs()).sum();
                values[(y * width + x) as usize] = diff as f32;
            }
        }
        Self { values }
    }

    /// The strong end of the change: the mean of the top fiftieth of the pixels that moved,
    /// which a lone noisy pixel can't throw off.
    fn peak(&self) -> f32 {
        let mut moved: Vec<f32> = self.values.iter().copied().filter(|value| *value > 0.0).collect();
        moved.sort_by(|a, b| b.total_cmp(a));
        let top = &moved[..(moved.len() / 50).max(1).min(moved.len())];
        top.iter().sum::<f32>() / top.len().max(1) as f32
    }

    fn at(&self, pos: Pos2, frame_width: u32) -> f32 {
        let mut total = 0.0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (x, y) = ((pos.x as i32 + dx) as u32, (pos.y as i32 + dy) as u32);
                total += self.values.get((y * frame_width + x) as usize).copied().unwrap_or(0.0);
            }
        }
        total / 25.0
    }

    /// The middle of what changed, weighted by how much.
    fn centroid(&self, frame_width: u32) -> Pos2 {
        let (mut sum, mut x_sum, mut y_sum) = (0.0, 0.0, 0.0);
        for (index, value) in self.values.iter().enumerate() {
            let (x, y) = ((index as u32 % frame_width) as f32, (index as u32 / frame_width) as f32);
            sum += value;
            x_sum += value * x;
            y_sum += value * y;
        }
        assert!(sum > 0.0, "the mask changed nothing that shows");
        pos2(x_sum / sum, y_sum / sum)
    }
}

fn frame_width(harness: &mut TestApp) -> u32 {
    capture(harness).width
}

fn darken(harness: &mut TestApp, mask: usize) {
    if let Some(edit) = harness.state_mut().state.edit_mut() {
        edit.recipe.masks[mask].adjustments.exposure = -3.0;
        edit.note("Mask Exposure", "", Step::New);
    }
}

fn near(a: Pos2, b: Pos2, tolerance: f32) -> bool {
    a.distance(b) <= tolerance
}

#[test]
fn a_radial_dragged_by_its_centre_lands_under_the_pointer() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Radial);
        darken(&mut harness, 0);
        let_settle(&mut harness);
        let target = on_photo(&harness, 0.32, 0.38);
        let centre = photo(&harness).center();
        drag(&mut harness, centre, target);
        let width = frame_width(&mut harness);
        let change = Change::measure(&mut harness);
        let middle = change.centroid(width);
        let tolerance = photo(&harness).width() * 0.06;
        assert!(near(middle, target, tolerance), "{}: changed around {middle:?}, dragged to {target:?}", case.name);
        // The handle sits on the pointer and hides the change under itself, so look beside it.
        let beside = [vec2(12.0, 0.0), vec2(-12.0, 0.0), vec2(0.0, 12.0), vec2(0.0, -12.0)]
            .into_iter()
            .map(|offset| change.at(target + offset, width))
            .fold(0.0, f32::max);
        assert!(
            beside > change.peak() * 0.25,
            "{}: {beside} beside the pointer of a peak of {}; changed around {middle:?}, pointer at {target:?}, mask {:?}",
            case.name,
            change.peak(),
            recipe(&harness).masks[0].components[0].shape
        );
        let far = on_photo(&harness, 0.85, 0.85);
        assert!(change.at(far, width) < beside * 0.1, "{}: the change reaches the far corner", case.name);
    }
}

#[test]
fn a_linear_dragged_by_its_line_puts_the_transition_under_the_pointer() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Linear);
        darken(&mut harness, 0);
        let_settle(&mut harness);
        let target = on_photo(&harness, 0.4, 0.6);
        let centre = photo(&harness).center();
        drag(&mut harness, centre, target);
        let width = frame_width(&mut harness);
        let change = Change::measure(&mut harness);
        let at_line = change.at(target, width);
        let peak = change.peak();
        assert!(peak > 0.0, "{}: the gradient changed nothing", case.name);
        assert!(
            at_line > peak * 0.2 && at_line < peak * 0.8,
            "{}: {at_line} under the pointer against a peak of {peak}, so the line isn't there",
            case.name
        );
    }
}

fn stroke(harness: &mut TestApp, from: Pos2, to: Pos2) {
    drag(harness, from, to);
}

#[test]
fn a_brush_stroke_paints_under_the_pointer() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Brush);
        darken(&mut harness, 0);
        harness.state_mut().state.local.brush.radius = 0.04;
        harness.state_mut().state.local.brush.flow = 1.0;
        harness.state_mut().state.local.brush.feather = 0.2;
        let_settle(&mut harness);
        let (from, to) = (on_photo(&harness, 0.3, 0.5), on_photo(&harness, 0.7, 0.5));
        stroke(&mut harness, from, to);
        let width = frame_width(&mut harness);
        let change = Change::measure(&mut harness);
        let middle = change.centroid(width);
        let expected = from.lerp(to, 0.5);
        assert!(near(middle, expected, photo(&harness).width() * 0.05), "{}: {middle:?} against {expected:?}", case.name);
        let peak = change.peak();
        for probe in [from + vec2(10.0, 0.0), expected, to - vec2(10.0, 0.0)] {
            assert!(change.at(probe, width) > peak * 0.5, "{}: the stroke is missing at {probe:?}", case.name);
        }
        let away = on_photo(&harness, 0.5, 0.85);
        assert!(change.at(away, width) < peak * 0.1, "{}: paint away from the stroke", case.name);
    }
}

#[test]
fn alt_erases_what_was_painted_under_the_pointer() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Brush);
        darken(&mut harness, 0);
        harness.state_mut().state.local.brush.radius = 0.04;
        harness.state_mut().state.local.brush.flow = 1.0;
        harness.state_mut().state.local.brush.feather = 0.2;
        let_settle(&mut harness);
        let (from, to) = (on_photo(&harness, 0.25, 0.5), on_photo(&harness, 0.75, 0.5));
        stroke(&mut harness, from, to);
        harness.event(Event::ModifiersChanged(Modifiers::ALT));
        harness.step();
        let (cut_from, cut_to) = (on_photo(&harness, 0.45, 0.5), on_photo(&harness, 0.55, 0.5));
        stroke(&mut harness, cut_from, cut_to);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.step();
        let width = frame_width(&mut harness);
        let change = Change::measure(&mut harness);
        let peak = change.peak();
        let hole = on_photo(&harness, 0.5, 0.5);
        assert!(change.at(hole, width) < peak * 0.3, "{}: alt didn't erase", case.name);
        assert!(change.at(from + vec2(10.0, 0.0), width) > peak * 0.5, "{}: alt erased the wrong end", case.name);
        assert!(change.at(to - vec2(10.0, 0.0), width) > peak * 0.5, "{}: alt erased the wrong end", case.name);
        let MaskShape::Brush { dabs } = &recipe(&harness).masks[0].components[0].shape else {
            panic!("not a brush");
        };
        assert!(dabs.iter().any(|dab| dab.erase) && dabs.iter().any(|dab| !dab.erase), "{}", case.name);
    }
}

#[test]
fn strokes_may_start_off_the_photo_and_cross_its_edge() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Brush);
        darken(&mut harness, 0);
        harness.state_mut().state.local.brush.radius = 0.05;
        harness.state_mut().state.local.brush.flow = 1.0;
        let_settle(&mut harness);
        let rect = photo(&harness);
        let y = rect.center().y;
        let outside = pos2(rect.left() - 12.0, y);
        let inside = pos2(rect.left() + rect.width() * 0.3, y);
        stroke(&mut harness, outside, inside);
        let MaskShape::Brush { dabs } = &recipe(&harness).masks[0].components[0].shape else {
            panic!("not a brush");
        };
        assert!(!dabs.is_empty(), "{}: a stroke from outside painted nothing", case.name);
        assert!(dabs.iter().all(|dab| dab.position.iter().all(|c| c.is_finite())), "{}", case.name);
        let width = frame_width(&mut harness);
        let change = Change::measure(&mut harness);
        assert!(change.at(pos2(rect.left() + rect.width() * 0.15, y), width) > change.peak() * 0.4, "{}: the part inside is missing", case.name);
        harness.key_press(Key::Escape);
        harness.step();
    }
}

#[test]
fn the_brackets_resize_the_stroke_in_screen_terms_on_any_photo() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Brush);
        darken(&mut harness, 0);
        harness.state_mut().state.local.brush.radius = 0.03;
        harness.state_mut().state.local.brush.flow = 1.0;
        harness.state_mut().state.local.brush.feather = 0.0;
        for _ in 0..3 {
            harness.key_press(Key::CloseBracket);
            harness.step();
        }
        let radius = harness.state().state.local.brush.radius;
        assert!((radius - 0.03 * 1.2_f32.powi(3)).abs() < 1e-4, "{}: {radius}", case.name);
        let_settle(&mut harness);
        let at = on_photo(&harness, 0.5, 0.5);
        stroke(&mut harness, at, at + vec2(12.0, 0.0));
        let width = frame_width(&mut harness);
        let change = Change::measure(&mut harness);
        let peak = change.peak();
        let rect = photo(&harness);
        let long_edge = rect.width().max(rect.height());
        let expected = radius * long_edge;
        let mut reach = 0.0_f32;
        for step in 0..200 {
            let probe = at + vec2(step as f32, 0.0);
            if change.at(probe, width) > peak * 0.5 {
                reach = step as f32;
            }
        }
        let reach = reach - 12.0;
        assert!(
            reach > expected * 0.6 && reach < expected * 1.3,
            "{}: the paint reaches {reach} px, the brush is {expected} px across its radius",
            case.name
        );
    }
}

fn luminance_under(frame: &Frame, pos: Pos2) -> f32 {
    let pixel = frame.pixel(pos.x as u32, pos.y as u32);
    0.2126 * f32::from(pixel[0]) + 0.7152 * f32::from(pixel[1]) + 0.0722 * f32::from(pixel[2])
}

#[test]
fn a_picked_colour_is_the_one_under_the_pointer() {
    for case in cases() {
        let mut harness = open(&case);
        harness.state_mut().state.add_mask(MaskKind::Colour);
        let frame = stable_frame(&mut harness);
        let points = [(0.1, 0.1), (0.9, 0.1), (0.5, 0.5), (0.1, 0.9), (0.9, 0.9), (0.5, 0.15)];
        let mut readings = Vec::new();
        for (x, y) in points {
            let at = on_photo(&harness, x, y);
            let shown = luminance_under(&frame, at);
            harness.state_mut().state.local.picking_colour = true;
            harness.hover_at(at);
            harness.step();
            for pressed in [true, false] {
                harness.event(Event::PointerButton {
                    pos: at,
                    button: eframe::egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
                harness.step();
            }
            harness.step();
            let MaskShape::ColorRange { samples, .. } = &recipe(&harness).masks[0].components[0].shape else {
                panic!("not a color range");
            };
            let sample = *samples.last().unwrap_or_else(|| panic!("{}: nothing sampled at {at:?}", case.name));
            readings.push((shown, 0.2126 * sample[0] + 0.7152 * sample[1] + 0.0722 * sample[2]));
        }
        for (i, a) in readings.iter().enumerate() {
            for b in &readings[i + 1..] {
                if (a.0 - b.0).abs() > 12.0 {
                    assert_eq!(
                        a.0 < b.0,
                        a.1 < b.1,
                        "{}: the sample doesn't follow what's shown ({a:?} against {b:?})",
                        case.name
                    );
                }
            }
        }
    }
}
