//! The mark on a thumbnail that belongs to a stack: how many photos it holds, and whether it
//! is the cover when the stack is open. It sits top left, after the flag: the top right corner
//! belongs to the edit badges.

use crate::ui::theme;
use eframe::egui::{Align2, Color32, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use unlight_catalog::{Flag, LibraryRow};

pub fn paint_stack_badge(ui: &Ui, cell: Rect, row: &LibraryRow) {
    let Some(stack) = row.stack else {
        return;
    };
    let painter = ui.painter();
    let text = if stack.collapsed { stack.size.to_string() } else if stack.cover { format!("1/{}", stack.size) } else { "·".to_owned() };
    let width = (text.chars().count() as f32 * 6.5 + 12.0).max(18.0);
    let left = if row.flag == Flag::Unflagged { 6.0 } else { 22.0 };
    let pill = Rect::from_min_size(pos2(cell.left() + left, cell.top() + 6.0), vec2(width, 16.0));
    if stack.collapsed {
        for step in [2.0, 1.0] {
            let behind = pill.translate(vec2(step * 2.0, step * 2.0 - 4.0));
            painter.rect_stroke(behind, 3.0, Stroke::new(1.0, Color32::from_black_alpha(160)), StrokeKind::Inside);
        }
    }
    painter.rect_filled(pill, 3.0, Color32::from_black_alpha(170));
    painter.rect_stroke(pill, 3.0, Stroke::new(1.0, if stack.cover { theme::ACCENT } else { theme::TEXT_FAINT }), StrokeKind::Inside);
    painter.text(pill.center(), Align2::CENTER_CENTER, text, theme::small(), theme::TEXT);
}
