//! The histogram: additive colour silhouettes, clip triangles in the corners and a readout
//! under the pointer. Dragging it moves the Basic slider for the tonal range under the pointer.

use super::paint;
use crate::{renderer::Histogram, ui::theme};
use eframe::egui::{
    Align2, Color32, CursorIcon, Id, Mesh, Pos2, Rect, Response, Role, Sense, Shape, Ui, WidgetInfo, pos2, vec2,
};

const HEIGHT: f32 = 104.0;
const TRIANGLE: f32 = 9.0;
/// Fraction of pixels that counts as clipped. Below this a few stray pixels would light it.
const CLIP_THRESHOLD: f32 = 2e-5;
/// Shapes the height so shadow detail shows next to a tall peak.
const HEIGHT_GAMMA: f32 = 0.6;

/// The five tonal ranges Lightroom lets you drag the histogram by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zone {
    Blacks,
    Shadows,
    #[default]
    Exposure,
    Highlights,
    Whites,
}

impl Zone {
    pub const ALL: [Self; 5] = [Self::Blacks, Self::Shadows, Self::Exposure, Self::Highlights, Self::Whites];

    pub fn name(self) -> &'static str {
        match self {
            Self::Blacks => "Blacks",
            Self::Shadows => "Shadows",
            Self::Exposure => "Exposure",
            Self::Highlights => "Highlights",
            Self::Whites => "Whites",
        }
    }

    /// Where the zone starts and ends across the histogram, 0..1. The end zones are wider
    /// than the tones they hold, so they are easy to grab.
    pub fn span(self) -> (f32, f32) {
        let edges = [0.0, 0.15, 0.35, 0.65, 0.85, 1.0];
        let index = Self::ALL.iter().position(|zone| *zone == self).unwrap_or(0);
        (edges[index], edges[index + 1])
    }

    pub fn at(level: f32) -> Self {
        Self::ALL
            .into_iter()
            .find(|zone| level < zone.span().1)
            .unwrap_or(Self::Whites)
    }
}

/// What dragging on the histogram did this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneDrag {
    pub zone: Zone,
    /// Movement this frame as a share of the histogram's width.
    pub moved: f32,
    pub fine: bool,
    /// Alt is down, so the photo should show where the zone acts.
    pub reveal: bool,
    pub started: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoneEvents {
    pub clip_clicked: bool,
    pub drag: Option<ZoneDrag>,
    pub reset: Option<Zone>,
    pub hovered: Option<Zone>,
}

/// What the histogram shows and whether it takes drags.
pub struct Input<'a> {
    pub histogram: Option<&'a Histogram>,
    pub clipping: bool,
    pub clipping_tip: &'a str,
    /// Dragging and double-clicking change the photo. Off without a live photo.
    pub editable: bool,
    /// The current value of a zone's slider, as text.
    pub value_text: &'a dyn Fn(Zone) -> String,
}

/// The zone a drag that began at `x` belongs to, kept for the whole drag so it never changes
/// under the pointer.
#[derive(Clone, Copy, Default)]
struct Latched(Zone);

/// Tallest bin away from the ends, which hold the clipped pixels and would dwarf the rest.
fn peak(histogram: &Histogram) -> f32 {
    (0..3)
        .flat_map(|channel| histogram.channel(channel)[1..255].iter())
        .copied()
        .max()
        .unwrap_or(1)
        .max(1) as f32
}

fn silhouette(rect: Rect, bins: &[u32], peak: f32, color: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    let columns = rect.width().ceil() as usize;
    let last = bins.len() - 1;
    for column in 0..=columns {
        let t = column as f32 / columns.max(1) as f32;
        let position = t * last as f32;
        let low = position.floor() as usize;
        let high = (low + 1).min(last);
        let blend = position - low as f32;
        let count = bins[low] as f32 * (1.0 - blend) + bins[high] as f32 * blend;
        let level = (count / peak).min(1.0).powf(HEIGHT_GAMMA);
        let x = rect.left() + t * rect.width();
        mesh.colored_vertex(pos2(x, rect.bottom()), color);
        mesh.colored_vertex(pos2(x, rect.bottom() - level * rect.height()), color);
    }
    for column in 0..columns as u32 {
        let first = column * 2;
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first + 1, first + 2, first + 3);
    }
    mesh
}

fn clip_color(fractions: [f32; 3]) -> Option<Color32> {
    let [red, green, blue] = fractions.map(|fraction| fraction > CLIP_THRESHOLD);
    (red || green || blue).then(|| {
        let level = |on: bool| if on { 240 } else { 70 };
        Color32::from_rgb(level(red), level(green), level(blue))
    })
}

fn clip_triangle(
    ui: &mut Ui,
    corner: Rect,
    left: bool,
    fractions: Option<[f32; 3]>,
    active: bool,
    tip: &str,
) -> Response {
    let id = ui.auto_id_with(tip);
    let response = ui.interact(corner, id, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), active, tip));
    let color = fractions.and_then(clip_color);
    let fill = match (color, active) {
        (Some(color), _) => color,
        (None, true) => theme::TEXT,
        (None, false) if response.hovered() => theme::TEXT_DIM,
        (None, false) => theme::TEXT_FAINT,
    };
    let (edge, inward) = if left {
        (corner.left() + 6.0, 1.0)
    } else {
        (corner.right() - 6.0, -1.0)
    };
    let top = corner.top() + 6.0;
    let points = [
        pos2(edge, top),
        pos2(edge + inward * TRIANGLE, top),
        pos2(edge, top + TRIANGLE),
    ];
    paint::triangle(ui.painter(), points, fill);
    response.on_hover_text(tip)
}

/// Draws the histogram and reports what the user did to it.
pub fn show(ui: &mut Ui, input: &Input<'_>) -> ZoneEvents {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let plot = rect.shrink2(vec2(6.0, 6.0));
    let sense = if input.editable { Sense::click_and_drag() } else { Sense::hover() };
    let id = ui.auto_id_with("histogram zones");
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Slider, input.editable, "Histogram"));
    ui.painter().rect_filled(rect, 3.0, theme::PANEL_DEEP);

    let mut events = ZoneEvents::default();
    let latch_id = id.with("latched");
    let level_at = |x: f32| ((x - plot.left()) / plot.width()).clamp(0.0, 1.0);
    let latched = ui.data(|data| data.get_temp::<Latched>(latch_id)).map(|latched| latched.0);
    let active = if response.dragged() || response.drag_stopped() {
        latched
    } else {
        None
    };
    let hovered = active.or_else(|| {
        let pointer = response.hover_pos()?;
        input.editable.then(|| Zone::at(level_at(pointer.x)))
    });
    events.hovered = hovered;
    if let Some(zone) = hovered {
        zone_highlight(ui, plot, zone, input, active.is_some());
    }

    for quarter in 1..4 {
        let x = plot.left() + plot.width() * quarter as f32 / 4.0;
        ui.painter().vline(x, plot.y_range(), (1.0, theme::DIVIDER));
    }
    if let Some(histogram) = input.histogram {
        let scale = peak(histogram);
        for (channel, color) in [(150, 44, 44), (44, 128, 54), (48, 62, 152)]
            .into_iter()
            .enumerate()
        {
            let additive = Color32::from_rgba_premultiplied(color.0, color.1, color.2, 0);
            let mesh = silhouette(plot, histogram.channel(channel), scale, additive);
            ui.painter().add(Shape::mesh(mesh));
        }
    }

    if input.editable {
        events = zone_gesture(ui, &response, events, plot, latch_id);
    }

    let shadows = input.histogram.map(Histogram::shadow_clipping);
    let highlights = input.histogram.map(Histogram::highlight_clipping);
    let corner = vec2(24.0, 24.0);
    let left = Rect::from_min_size(rect.min, corner);
    let right = Rect::from_min_size(pos2(rect.max.x - corner.x, rect.min.y), corner);
    events.clip_clicked = clip_triangle(
        ui,
        left,
        true,
        shadows,
        input.clipping,
        &format!("Shadow {}", input.clipping_tip),
    )
    .clicked();
    events.clip_clicked |= clip_triangle(
        ui,
        right,
        false,
        highlights,
        input.clipping,
        &format!("Highlight {}", input.clipping_tip),
    )
    .clicked();

    if let (Some(histogram), Some(pointer)) = (input.histogram, response.hover_pos()) {
        readout(ui, plot, histogram, pointer);
    }
    events
}

/// Turns the pointer into a zone drag or reset, latching the zone for the length of a drag.
fn zone_gesture(ui: &Ui, response: &Response, mut events: ZoneEvents, plot: Rect, latch_id: Id) -> ZoneEvents {
    let level_at = |x: f32| ((x - plot.left()) / plot.width()).clamp(0.0, 1.0);
    if response.double_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        events.reset = Some(Zone::at(level_at(pointer.x)));
        return events;
    }
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if response.drag_started()
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        let zone = Zone::at(level_at(origin.x));
        ui.data_mut(|data| data.insert_temp(latch_id, Latched(zone)));
        events.hovered = Some(zone);
    }
    let latched = ui.data(|data| data.get_temp::<Latched>(latch_id));
    if response.dragged()
        && let Some(Latched(zone)) = latched
    {
        let (fine, reveal) = ui.input(|input| (input.modifiers.shift, input.modifiers.alt));
        events.drag = Some(ZoneDrag {
            zone,
            moved: response.drag_delta().x / plot.width().max(1.0),
            fine,
            reveal,
            started: response.drag_started(),
        });
    }
    if !response.dragged() && !response.drag_stopped() {
        ui.data_mut(|data| data.remove_temp::<Latched>(latch_id));
    }
    events
}

/// Shades a zone and names it with its slider's value.
fn zone_highlight(ui: &Ui, plot: Rect, zone: Zone, input: &Input<'_>, held: bool) {
    let (from, to) = zone.span();
    let band = Rect::from_x_y_ranges(
        (plot.left() + from * plot.width())..=(plot.left() + to * plot.width()),
        plot.y_range(),
    );
    let painter = ui.painter();
    painter.rect_filled(band, 2.0, Color32::from_white_alpha(if held { 34 } else { 20 }));
    let text = format!("{}  {}", zone.name(), (input.value_text)(zone));
    let galley = painter.layout_no_wrap(text, theme::small(), theme::TEXT);
    let half = galley.size().x * 0.5 + 4.0;
    let center = (band.center().x).clamp(plot.left() + half, plot.right() - half);
    let box_rect = Align2::CENTER_TOP
        .anchor_size(pos2(center, plot.top() + 2.0), galley.size())
        .expand2(vec2(4.0, 1.0));
    painter.rect_filled(box_rect, 2.0, Color32::from_black_alpha(170));
    painter.galley(box_rect.min + vec2(4.0, 1.0), galley, theme::TEXT);
}

fn readout(ui: &Ui, plot: Rect, histogram: &Histogram, pointer: Pos2) {
    let level = ((pointer.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
    let bin = (level * 255.0).round() as usize;
    let painter = ui.painter();
    painter.vline(
        pointer.x.clamp(plot.left(), plot.right()),
        plot.y_range(),
        (1.0, Color32::from_white_alpha(70)),
    );
    let share =
        |channel: usize| histogram.channel(channel)[bin] as f32 / histogram.total.max(1) as f32 * 100.0;
    let text = format!(
        "{}  {}%   R {:.1}  G {:.1}  B {:.1}",
        Zone::at(level).name(),
        (level * 100.0).round(),
        share(0),
        share(1),
        share(2)
    );
    let anchor = pos2(plot.center().x, plot.bottom() - 2.0);
    let galley = painter.layout_no_wrap(text, theme::small(), theme::TEXT);
    let box_rect = Align2::CENTER_BOTTOM
        .anchor_size(anchor, galley.size())
        .expand2(vec2(4.0, 1.0));
    painter.rect_filled(box_rect, 2.0, Color32::from_black_alpha(160));
    painter.galley(box_rect.min + vec2(4.0, 1.0), galley, theme::TEXT);
}

/// The camera settings line under the histogram.
pub fn exposure_line(ui: &mut Ui, parts: &[String]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let count = parts.len().max(1) as f32;
    let cell = rect.width() / count;
    for (index, part) in parts.iter().enumerate() {
        let center = pos2(rect.left() + cell * (index as f32 + 0.5), rect.center().y);
        ui.painter().text(
            center,
            Align2::CENTER_CENTER,
            part,
            theme::small(),
            theme::TEXT_DIM,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_map_to_lightroom_zones() {
        assert_eq!(Zone::at(0.05), Zone::Blacks);
        assert_eq!(Zone::at(0.5), Zone::Exposure);
        assert_eq!(Zone::at(1.0), Zone::Whites);
    }

    #[test]
    fn zones_tile_the_histogram_and_the_ends_are_wide_enough_to_grab() {
        let mut edge = 0.0;
        for zone in Zone::ALL {
            let (from, to) = zone.span();
            assert_eq!(from, edge);
            edge = to;
        }
        assert_eq!(edge, 1.0);
        assert!(Zone::Blacks.span().1 >= 0.12 && 1.0 - Zone::Whites.span().0 >= 0.12);
    }

    #[test]
    fn clip_colour_shows_which_channels_clipped() {
        assert_eq!(clip_color([0.0, 0.0, 0.0]), None);
        assert_eq!(clip_color([1.0, 0.0, 0.0]), Some(Color32::from_rgb(240, 70, 70)));
        assert_eq!(
            clip_color([1.0, 1.0, 1.0]),
            Some(Color32::from_rgb(240, 240, 240))
        );
    }

    #[test]
    fn peak_ignores_the_clipped_ends() {
        let mut bins = vec![0u32; 768];
        bins[0] = 1_000_000;
        bins[100] = 50;
        assert_eq!(peak(&Histogram::new(bins)), 50.0);
    }

    #[test]
    fn scale_floor_avoids_dividing_by_zero() {
        assert_eq!(peak(&Histogram::new(vec![0; 768])), 1.0);
    }
}
