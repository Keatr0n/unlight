//! Alt on a slider, and dragging the histogram, through the real app and engine on a
//! synthetic photo.

mod support;

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use support::{drag, editing_app, editing_raw, recipe, slider_rect, steps, synthetic_raw};
use unlight_app::{app::App, state::Compare};

type TestHarness = Harness<'static, App>;

fn hold(harness: &TestHarness, modifiers: Modifiers) {
    harness.event(Event::ModifiersChanged(modifiers));
}

fn button(harness: &TestHarness, pos: Pos2, pressed: bool) {
    harness.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

/// Presses the pointer on `at` with Alt held, and lets the frames run.
fn press_with_alt(harness: &mut TestHarness, at: Pos2) {
    harness.hover_at(at);
    harness.step();
    hold(harness, Modifiers::ALT);
    button(harness, at, true);
    harness.run_steps(3);
}

fn release_alt(harness: &mut TestHarness) {
    hold(harness, Modifiers::NONE);
    harness.run_steps(3);
}

fn release_mouse(harness: &mut TestHarness, at: Pos2) {
    button(harness, at, false);
    harness.run_steps(3);
}

fn tag(harness: &TestHarness) -> Option<String> {
    harness.state().viewport.reveal_tag.clone()
}

fn photo_pixel(harness: &mut TestHarness) -> [u8; 4] {
    let photo = harness.state().viewport.photo_rect.expect("a photo on screen");
    harness
        .render()
        .expect("frame")
        .get_pixel(photo.center().x as u32, photo.center().y as u32)
        .0
}

#[test]
fn alt_on_exposure_shows_clipping_until_alt_is_released() {
    let mut harness = editing_app();
    let normal = photo_pixel(&mut harness);
    assert!(normal[0] > 20, "{normal:?}");
    let track = slider_rect(&harness, "Exposure");
    press_with_alt(&mut harness, track.center());
    assert_eq!(tag(&harness).as_deref(), Some("Exposure: clipping"));
    assert_eq!(photo_pixel(&mut harness)[..3], [0, 0, 0], "nothing is clipped, so the frame is black");

    release_alt(&mut harness);
    assert_eq!(tag(&harness), None);
    let back = photo_pixel(&mut harness);
    assert!(back[0] > 20, "{back:?}");
}

#[test]
fn alt_pressed_mid_drag_switches_at_once_and_releasing_the_mouse_ends_it() {
    let mut harness = editing_app();
    let track = slider_rect(&harness, "Exposure");
    harness.hover_at(track.center());
    harness.step();
    button(&harness, track.center(), true);
    harness.run_steps(2);
    assert_eq!(tag(&harness), None);

    let moved = track.center() + vec2(20.0, 0.0);
    hold(&harness, Modifiers::ALT);
    harness.event(Event::PointerMoved(moved));
    harness.run_steps(2);
    assert!(tag(&harness).is_some(), "Alt mid drag shows the view");

    release_mouse(&mut harness, moved);
    assert_eq!(tag(&harness), None, "releasing the mouse ends it even with Alt down");
}

#[test]
fn a_reveal_leaves_no_history_behind() {
    let mut harness = editing_app();
    let before = steps(&harness);
    let track = slider_rect(&harness, "Contrast");
    press_with_alt(&mut harness, track.center());
    release_mouse(&mut harness, track.center());
    release_alt(&mut harness);
    assert_eq!(steps(&harness), before);
}

#[test]
fn a_tone_slider_reveals_in_grey_where_it_acts() {
    let mut harness = editing_raw(&synthetic_raw(600, 400, 0, [1.0, 0.8, 0.55]), 1);
    let normal = photo_pixel(&mut harness);
    assert!(normal[0] > normal[2] + 20, "the photo is tinted: {normal:?}");
    let track = slider_rect(&harness, "Saturation");
    press_with_alt(&mut harness, track.center());
    assert_eq!(tag(&harness).as_deref(), Some("Saturation: effect area"));
    let shown = photo_pixel(&mut harness);
    assert!(shown[0] == shown[1] && shown[1] == shown[2], "{shown:?}");
    assert!(shown[0] > 20, "saturation changes this photo: {shown:?}");
}

#[test]
fn white_balance_has_no_view() {
    let mut harness = editing_app();
    let track = slider_rect(&harness, "Temp");
    press_with_alt(&mut harness, track.center());
    assert_eq!(tag(&harness), None);
}

#[test]
fn a_reveal_works_in_side_by_side_and_split_view() {
    for compare in [Compare::SideBySide, Compare::Split] {
        let mut harness = editing_app();
        harness.state_mut().state.compare = compare;
        harness.run_steps(3);
        let track = slider_rect(&harness, "Contrast");
        press_with_alt(&mut harness, track.center());
        assert_eq!(tag(&harness).as_deref(), Some("Contrast: effect area"), "{compare:?}");
    }
}

#[test]
fn the_wheel_only_steps_a_slider_over_its_track() {
    let mut harness = editing_app();
    let track = slider_rect(&harness, "Exposure");
    let label_point = Pos2::new(track.left() - 60.0, track.center().y);
    let beside = Rect::from_center_size(track.center(), vec2(track.width(), 14.0));
    assert!(beside.contains(track.center()));
    harness.hover_at(label_point);
    harness.step();
    harness.hover_at(label_point + vec2(1.0, 0.0));
    harness.step();
    harness.event(Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        phase: eframe::egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: eframe::egui::MouseWheelSource::Unknown,
    });
    harness.step();
    assert_eq!(recipe(&harness).basic.exposure, 0.0, "the label isn't part of the wheel's area");

    let above = Pos2::new(track.center().x, track.top() + 1.0);
    harness.hover_at(above);
    harness.step();
    harness.hover_at(above + vec2(1.0, 0.0));
    harness.step();
    harness.event(Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        phase: eframe::egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: eframe::egui::MouseWheelSource::Unknown,
    });
    harness.step();
    assert_eq!(recipe(&harness).basic.exposure, 0.0, "nor the gap above the track");
}

fn histogram_area(harness: &TestHarness) -> Rect {
    harness.get_by_label("Histogram").rect()
}

#[test]
fn dragging_the_histogram_moves_the_slider_for_the_zone_in_one_undo_step() {
    let mut harness = editing_app();
    let area = histogram_area(&harness);
    let start = Pos2::new(area.left() + area.width() * 0.5, area.center().y);
    let before = steps(&harness);
    drag(&mut harness, start, start + vec2(60.0, 0.0));
    assert!(recipe(&harness).basic.exposure > 0.3, "{}", recipe(&harness).basic.exposure);
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(recipe(&harness).basic.blacks, 0.0);
}
