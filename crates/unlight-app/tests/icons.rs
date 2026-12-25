//! Every painted icon, on a labelled contact sheet at the scales the app runs at, and checks
//! that each sits in the middle of its box. Set `UNLIGHT_SNAPSHOTS` to write the sheets out
//! for looking at.

use eframe::egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use egui_kittest::Harness;
use std::{env, fs, path::PathBuf};
use unlight_app::ui::{
    theme,
    widgets::icons::{self, Icon},
};

const CELL: f32 = 64.0;
const COLUMNS: usize = 8;

fn sheet(ui: &mut Ui, cell: f32, columns: usize, labels: bool) {
    let rows = Icon::ALL.len().div_ceil(columns);
    let (area, _) = ui.allocate_exact_size(vec2(cell * columns as f32, cell * rows as f32), Sense::hover());
    ui.painter().rect_filled(area, 0.0, theme::PANEL);
    for (index, icon) in Icon::ALL.into_iter().enumerate() {
        let (column, row) = (index % columns, index / columns);
        let origin = area.min + vec2(column as f32 * cell, row as f32 * cell);
        let box_rect = Rect::from_min_size(origin, vec2(cell, cell));
        let icon_rect = Rect::from_center_size(box_rect.center() - vec2(0.0, if labels { 5.0 } else { 0.0 }), vec2(28.0, 24.0));
        icons::paint(ui.painter(), icon_rect, icon, theme::TEXT);
        if labels {
            ui.painter().text(
                pos2(box_rect.center().x, box_rect.bottom() - 7.0),
                Align2::CENTER_CENTER,
                format!("{icon:?}"),
                theme::small(),
                theme::TEXT_FAINT,
            );
        }
    }
}

/// Renders a sheet, writes it to `file` when snapshots are on, and says whether anything was drawn.
fn render_sheet(scale: f32, cell: f32, columns: usize, labels: bool, file: &str) -> bool {
    let rows = Icon::ALL.len().div_ceil(columns);
    let size = vec2(cell * columns as f32, cell * rows as f32);
    let mut harness = Harness::builder()
        .with_size(size + vec2(16.0, 16.0))
        .with_pixels_per_point(scale)
        .with_context_setup(theme::install)
        .build_ui(move |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.set_min_size(size);
            sheet(ui, cell, columns, labels);
        });
    harness.run();
    let image = harness.render().expect("rendering the sheet");
    if let Some(directory) = snapshot_dir() {
        image.save(directory.join(file)).expect("writing the sheet");
    }
    image.pixels().any(|pixel| pixel.0[..3] != image.get_pixel(0, 0).0[..3])
}

fn snapshot_dir() -> Option<PathBuf> {
    let directory = PathBuf::from(env::var_os("UNLIGHT_SNAPSHOTS")?);
    fs::create_dir_all(&directory).expect("creating the snapshot directory");
    Some(directory)
}

#[test]
fn the_contact_sheets_render_at_every_scale() {
    for (scale, name) in [(1.0, "1x"), (1.25, "1.25x"), (1.5, "1.5x"), (2.0, "2x")] {
        assert!(render_sheet(scale, CELL, COLUMNS, true, &format!("icons_{name}.png")));
    }
    assert!(render_sheet(8.0, 28.0, 6, false, "icons_8x.png"));
}

/// The box of pixels an icon lights, in points from the middle of its rect.
fn ink(icon: Icon) -> Option<Rect> {
    let middle = std::rc::Rc::new(std::cell::Cell::new(pos2(0.0, 0.0)));
    let shared = middle.clone();
    const SCALE: f32 = 8.0;
    const SIDE: f32 = 32.0;
    let mut harness = Harness::builder()
        .with_size(vec2(SIDE, SIDE))
        .with_pixels_per_point(SCALE)
        .with_context_setup(theme::install)
        .build_ui(move |ui| {
            let (area, _) = ui.allocate_exact_size(vec2(SIDE, SIDE), Sense::hover());
            shared.set(area.center());
            ui.painter().rect_filled(area, 0.0, Color32::BLACK);
            icons::paint(ui.painter(), Rect::from_center_size(area.center(), vec2(28.0, 24.0)), icon, Color32::WHITE);
        });
    harness.run();
    let image = harness.render().expect("rendering the icon");
    let (mut min, mut max) = ((u32::MAX, u32::MAX), (0, 0));
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel.0[0] > 40 {
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        }
    }
    (min.0 != u32::MAX).then(|| {
        let centre = middle.get().to_vec2();
        let to_points = |x: u32, y: u32| pos2(x as f32 / SCALE, y as f32 / SCALE) - centre;
        Rect::from_min_max(to_points(min.0, min.1), to_points(max.0 + 1, max.1 + 1))
    })
}

#[test]
fn every_icon_is_drawn_inside_its_box_and_roughly_centred() {
    let mut problems = Vec::new();
    for icon in Icon::ALL {
        let Some(bounds) = ink(icon) else {
            problems.push(format!("{icon:?} draws nothing"));
            continue;
        };
        let off = bounds.center().to_vec2();
        if off.x.abs() > 0.75 || off.y.abs() > 0.75 {
            problems.push(format!("{icon:?} is off centre by {off:?}"));
        }
        if bounds.width() > 17.0 || bounds.height() > 17.0 {
            problems.push(format!("{icon:?} is too big: {:?}", bounds.size()));
        }
        if bounds.width() < 7.0 && bounds.height() < 7.0 {
            problems.push(format!("{icon:?} is too small: {:?}", bounds.size()));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}
