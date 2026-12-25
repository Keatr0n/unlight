//! Drag and drop inside the window: photos onto collections and keywords, collections into
//! sets. egui carries the payload, and these helpers keep every target looking the same.

use crate::ui::theme;
use eframe::egui::{
    Align2, Color32, Context, CursorIcon, DragAndDrop, Id, LayerId, Order, Response, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use unlight_catalog::{CollectionId, VariantId};

/// The photos being dragged: the selection, or the one photo picked up if it wasn't selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photos(pub Vec<VariantId>);

/// A collection being moved into a set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionMove(pub CollectionId);

/// Starts a drag of photos from `response`, with `ids` computed only when the drag begins.
pub fn offer_photos(response: &Response, ids: impl FnOnce() -> Vec<VariantId>) {
    if response.drag_started() {
        response.dnd_set_drag_payload(Photos(ids()));
    }
}

pub fn photos_in_flight(ctx: &Context) -> bool {
    DragAndDrop::has_payload_of_type::<Photos>(ctx)
}

pub fn collection_in_flight(ctx: &Context) -> bool {
    DragAndDrop::has_payload_of_type::<CollectionMove>(ctx)
}

/// What a drop target does with a payload held over it or released on it.
#[derive(Debug, PartialEq, Eq)]
pub enum Hit<T> {
    Nothing,
    Over,
    Released(T),
}

/// Makes `response` a target for photos, outlined while photos are over it.
pub fn photo_target(ui: &Ui, response: &Response) -> Hit<Vec<VariantId>> {
    if let Some(payload) = response.dnd_release_payload::<Photos>() {
        return Hit::Released(payload.0.clone());
    }
    if response.dnd_hover_payload::<Photos>().is_some() {
        highlight(ui, response);
        return Hit::Over;
    }
    Hit::Nothing
}

pub fn collection_target(ui: &Ui, response: &Response) -> Hit<CollectionId> {
    if let Some(payload) = response.dnd_release_payload::<CollectionMove>() {
        return Hit::Released(payload.0);
    }
    if response.dnd_hover_payload::<CollectionMove>().is_some() {
        highlight(ui, response);
        return Hit::Over;
    }
    Hit::Nothing
}

fn highlight(ui: &Ui, response: &Response) {
    let rect = response.rect;
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, theme::ACCENT.gamma_multiply(0.18));
    painter.rect_stroke(rect, 3.0, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
}

/// The count badge that follows the pointer while photos are carried. Call once per frame,
/// after everything else has been laid out.
pub fn paint_carried(ctx: &Context) {
    let Some(payload) = DragAndDrop::payload::<Photos>(ctx) else {
        return;
    };
    let Some(pointer) = ctx.pointer_latest_pos() else {
        return;
    };
    ctx.set_cursor_icon(CursorIcon::Grabbing);
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("carried photos")));
    let count = payload.0.len();
    let center = pointer + vec2(16.0, 16.0);
    for step in (1..count.min(3)).rev() {
        let offset = step as f32 * 3.0;
        let card = eframe::egui::Rect::from_center_size(center + vec2(offset, offset), vec2(28.0, 22.0));
        painter.rect_filled(card, 3.0, theme::PANEL_RAISED);
        painter.rect_stroke(card, 3.0, Stroke::new(1.0, theme::TEXT_FAINT), StrokeKind::Inside);
    }
    let card = eframe::egui::Rect::from_center_size(center, vec2(28.0, 22.0));
    painter.rect_filled(card, 3.0, theme::PANEL_RAISED);
    painter.rect_stroke(card, 3.0, Stroke::new(1.0, theme::HANDLE), StrokeKind::Inside);
    let badge = pos2(card.right(), card.top());
    let text = count.to_string();
    let width = (text.len() as f32 * 7.0 + 10.0).max(18.0);
    let pill = eframe::egui::Rect::from_center_size(badge, vec2(width, 16.0));
    painter.rect_filled(pill, 8.0, theme::ACCENT);
    painter.text(pill.center(), Align2::CENTER_CENTER, text, theme::small(), Color32::from_gray(0x10));
}
