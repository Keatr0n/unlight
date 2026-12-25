//! One row of a source tree: folders, collection sets and keywords. The indent and the
//! disclosure triangle are drawn, so nesting reads the same wherever it appears.

use crate::ui::{theme, widgets::icons};
use eframe::egui::{Align2, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2};

const INDENT: f32 = 14.0;
const HEIGHT: f32 = 22.0;
const TRIANGLE_SLOT: f32 = 16.0;

pub struct TreeRow<'a> {
    pub label: &'a str,
    pub count: Option<u64>,
    pub depth: usize,
    /// `Some(open)` for a row that has children to show or hide.
    pub open: Option<bool>,
    pub selected: bool,
    pub dim: bool,
    pub drag: bool,
}

impl<'a> TreeRow<'a> {
    pub fn new(label: &'a str) -> Self {
        Self { label, count: None, depth: 0, open: None, selected: false, dim: false, drag: false }
    }

    pub fn count(mut self, count: Option<u64>) -> Self {
        self.count = count;
        self
    }

    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn open(mut self, open: Option<bool>) -> Self {
        self.open = open;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    pub fn draggable(mut self) -> Self {
        self.drag = true;
        self
    }
}

pub struct TreeResponse {
    pub response: Response,
    /// The triangle was clicked, not the row.
    pub toggled: bool,
}

pub fn tree_row(ui: &mut Ui, row: &TreeRow) -> TreeResponse {
    let sense = if row.drag { Sense::click_and_drag() } else { Sense::click() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), sense);
    response.widget_info(|| WidgetInfo::selected(Role::ListItem, true, row.selected, row.label));
    if row.selected {
        ui.painter().rect_filled(rect, 3.0, theme::PANEL_RAISED);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme::PANEL_HOVER);
    }
    let left = rect.left() + 6.0 + row.depth as f32 * INDENT;
    let slot = eframe::egui::Rect::from_min_size(pos2(left, rect.top()), vec2(TRIANGLE_SLOT, HEIGHT));
    if let Some(open) = row.open {
        let openness = if open { 1.0 } else { 0.0 };
        icons::chevron(ui.painter(), slot.center(), openness, theme::TEXT_FAINT);
    }
    let toggled = row.open.is_some()
        && response.clicked()
        && response.interact_pointer_pos().is_some_and(|pointer| slot.expand2(vec2(2.0, 0.0)).contains(pointer));
    let color = match (row.selected, row.dim) {
        (true, _) => theme::TEXT,
        (false, true) => theme::TEXT_FAINT,
        (false, false) => theme::TEXT_DIM,
    };
    let text_left = left + TRIANGLE_SLOT;
    let painter = ui.painter_at(rect);
    let count_text = row.count.map(|count| count.to_string());
    let count_width = count_text.as_ref().map_or(0.0, |text| text.len() as f32 * 7.0 + 12.0);
    let label_area = eframe::egui::Rect::from_min_max(
        pos2(text_left, rect.top()),
        pos2(rect.right() - count_width - 4.0, rect.bottom()),
    );
    ui.painter_at(label_area).text(
        pos2(text_left, rect.center().y),
        Align2::LEFT_CENTER,
        row.label,
        theme::body(),
        color,
    );
    if let Some(text) = count_text {
        painter.text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            text,
            theme::small(),
            theme::TEXT_FAINT,
        );
    }
    TreeResponse { response, toggled }
}
