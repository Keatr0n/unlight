//! The strip of thumbnails along the bottom.

use crate::{
    action::{Action, tip},
    darkroom::Darkroom,
    pictures::Standing,
    state::{
        AppState,
        library::{ClickKind, title},
        transfer::count_of,
    },
    ui::{
        dnd, photo_menu,
        stack_badge::paint_stack_badge,
        theme,
        top_bar::{export_items, turn_items},
        viewport::paint_preview,
        widgets::{
            controls::divider,
            icons::{self, Icon},
        },
    },
};
use eframe::egui::{
    self, Align2, Color32, Frame, Modifiers, Panel, Rect, Role, ScrollArea, Sense, StrokeKind, Ui,
    WidgetInfo, pos2, scroll_area::ScrollBarVisibility, vec2,
};
use unlight_catalog::{Flag, Label, LibraryRow, PhotoStatus, PreviewSize};
use unlight_recipe::Orientation;

const CELL_WIDTH: f32 = 116.0;
const CELL_HEIGHT: f32 = 76.0;
const CELL_GAP: f32 = 4.0;

pub fn label_color(label: Label) -> Option<Color32> {
    match label {
        Label::None => None,
        Label::Red => Some(theme::LABEL_RED),
        Label::Yellow => Some(theme::LABEL_YELLOW),
        Label::Green => Some(theme::LABEL_GREEN),
        Label::Blue => Some(theme::LABEL_BLUE),
        Label::Purple => Some(theme::LABEL_PURPLE),
    }
}

/// Fits an image of `size` inside `area`, centred.
pub fn fitted(area: Rect, size: egui::Vec2) -> Rect {
    let scale = (area.width() / size.x.max(1.0)).min(area.height() / size.y.max(1.0));
    Rect::from_center_size(area.center(), size * scale)
}

pub fn click_kind(modifiers: Modifiers) -> ClickKind {
    if modifiers.shift {
        ClickKind::Extend
    } else if modifiers.command {
        ClickKind::Toggle
    } else {
        ClickKind::Replace
    }
}

/// The edit badges along the top right of a picture: crop and adjustments, with the
/// adjustments showing when the picture isn't final. They sit left of a warning if there is
/// one, so the two never overlap.
fn paint_edit_badges(ui: &Ui, cell: Rect, row: &LibraryRow, darkroom: &Darkroom) {
    let standing = darkroom.standing(row);
    let adjusted = row.edited || row.recipe_hash.is_some() || standing != Standing::Settled;
    if !adjusted && !row.cropped {
        return;
    }
    let painter = ui.painter();
    let mut x = cell.right() - if row.status == PhotoStatus::Available { 12.0 } else { 30.0 };
    let mut badge = |icon: Icon, color: Color32| {
        let area = Rect::from_center_size(pos2(x, cell.top() + 12.0), vec2(16.0, 16.0));
        painter.circle_filled(area.center(), 9.0, Color32::from_black_alpha(205));
        icons::paint(painter, area, icon, color);
        x -= 20.0;
    };
    if row.cropped {
        badge(Icon::Crop, theme::TEXT);
    }
    match standing {
        Standing::Settled => badge(Icon::Edited, theme::TEXT),
        Standing::Unsaved => badge(Icon::Edited, theme::ACCENT),
        Standing::Rendering => badge(Icon::Updating, theme::TEXT_DIM),
    }
}

/// Draws a thumbnail's flag, stars, label, edit state and any problem on top of it.
pub fn paint_badges(ui: &Ui, cell: Rect, row: &LibraryRow, darkroom: &Darkroom) {
    paint_edit_badges(ui, cell, row, darkroom);
    let painter = ui.painter();
    let corner = Rect::from_center_size(cell.min + vec2(10.0, 10.0), vec2(14.0, 14.0));
    match row.flag {
        Flag::Pick => icons::paint(painter, corner, Icon::Flag, theme::PICK),
        Flag::Reject => icons::paint(painter, corner, Icon::Close, theme::REJECT),
        Flag::Unflagged => {}
    }
    if row.status != PhotoStatus::Available {
        let warning = Rect::from_center_size(pos2(cell.right() - 12.0, cell.top() + 12.0), vec2(16.0, 16.0));
        painter.circle_filled(warning.center(), 10.0, Color32::from_black_alpha(150));
        icons::paint(painter, warning, Icon::Warning, theme::ERROR);
    }
    if row.copy_name.is_some() {
        let corner = pos2(cell.right() - 3.0, cell.bottom() - 3.0);
        let points = [corner, corner - vec2(10.0, 0.0), corner - vec2(0.0, 10.0)];
        crate::ui::widgets::paint::triangle(painter, points, theme::TEXT);
    }
    for star in 0..row.rating {
        let center = pos2(cell.left() + 9.0 + f32::from(star) * 10.0, cell.bottom() - 9.0);
        painter.circle_filled(center, 6.0, Color32::from_black_alpha(90));
        icons::star(painter, center, 4.0, theme::TEXT);
    }
    if let Some(color) = label_color(row.label) {
        let bar = Rect::from_min_max(pos2(cell.left(), cell.bottom() - 3.0), cell.right_bottom());
        painter.rect_filled(bar, 0.0, color);
    }
}

/// Fills a thumbnail's area with its picture, or a calm placeholder while it loads.
/// Returns where the picture ended up, which badges belong to, or `area` if there is none.
pub fn paint_thumbnail(ui: &Ui, area: Rect, row: &LibraryRow, darkroom: &Darkroom) -> Rect {
    match darkroom.picture(row, PreviewSize::Grid) {
        Some(picture) => paint_preview(ui, area, picture.texture, picture.turned),
        None => area,
    }
}

struct CellResult {
    drag_started: bool,
    menu_choice: Option<photo_menu::Choice>,
    clicked: bool,
    double_clicked: bool,
    right_clicked: bool,
    wants_remove: bool,
    wants_turn: Option<Orientation>,
    wants_export: Option<Action>,
}

fn cell(
    ui: &mut Ui,
    rect: Rect,
    row: &LibraryRow,
    darkroom: &Darkroom,
    focused: bool,
    selected: bool,
    state: &AppState,
) -> CellResult {
    let id = ui.scope_id().with(("film cell", row.variant.0));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    dnd::offer_photos(&response, || {
        if selected { state.library.selection() } else { vec![row.variant] }
    });
    response.widget_info(|| WidgetInfo::selected(Role::ListItem, true, selected, title(row)));
    let fill = if selected {
        theme::PANEL_RAISED
    } else if response.hovered() {
        theme::PANEL_HOVER
    } else {
        theme::PANEL_DEEP
    };
    ui.painter().rect_filled(rect, 3.0, fill);
    let picture_area = rect.shrink(2.0);
    let shown = paint_thumbnail(ui, picture_area, row, darkroom);
    paint_badges(ui, shown, row, darkroom);
    paint_stack_badge(ui, shown, row);
    if focused {
        ui.painter()
            .rect_stroke(rect, 3.0, (1.5, theme::HANDLE), StrokeKind::Inside);
    }
    let mut wants_remove = false;
    let mut wants_turn = None;
    let mut menu_choice = None;
    let mut wants_export = None;
    response.context_menu(|ui| {
        wants_turn = turn_items(ui);
        ui.separator();
        menu_choice = photo_menu::items(ui, state);
        wants_export = export_items(ui, &state.export_prefs);
        ui.separator();
        if ui.button(tip("Remove from Catalog…", Action::DeleteSelected)).clicked() {
            wants_remove = true;
            ui.close();
        }
    });
    let result = CellResult {
        drag_started: response.drag_started() && !selected,
        menu_choice,
        clicked: response.clicked(),
        double_clicked: response.double_clicked(),
        right_clicked: response.secondary_clicked() && !selected,
        wants_remove,
        wants_turn,
        wants_export,
    };
    response.on_hover_text(title(row));
    result
}

pub fn show(ui: &mut Ui, state: &mut AppState, darkroom: &mut Darkroom) {
    if !state.panels.filmstrip {
        return;
    }
    let frame = Frame::new().fill(theme::PANEL).inner_margin(egui::Margin {
        left: 8,
        right: 8,
        top: 0,
        bottom: 6,
    });
    Panel::bottom("filmstrip")
        .exact_size(theme::FILMSTRIP_HEIGHT)
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            divider(ui);
            info_row(ui, state);
            strip(ui, state, darkroom);
        });
}

fn info_row(ui: &mut Ui, state: &AppState) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let count = state.library.len();
    if count > 0 {
        let selected = state.library.selection_len();
        let photos = count_of(count, "photo", "photos");
        let text = if selected > 1 {
            format!("{photos}, {selected} selected")
        } else {
            photos
        };
        ui.painter().text(
            rect.left_center() + vec2(4.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            theme::small(),
            theme::TEXT_FAINT,
        );
    }
}

fn strip(ui: &mut Ui, state: &mut AppState, darkroom: &mut Darkroom) {
    let focus = state.library.focus();
    let count = state.library.len();
    let pitch = CELL_WIDTH + CELL_GAP;
    let scroll_id = egui::Id::unique("filmstrip scroll target");
    let last_scrolled: Option<usize> = ui.data(|data| data.get_temp(scroll_id));
    let modifiers = ui.input(|input| input.modifiers);
    let mut clicked = None;
    let mut opened = None;
    let mut wants_remove = false;
    let mut wants_turn = None;
    let mut menu_choice = None;
    let mut wants_export = None;
    ScrollArea::horizontal()
        .auto_shrink([false, false])
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .show_viewport(ui, |ui, viewport| {
            ui.set_min_size(vec2(pitch * count as f32, CELL_HEIGHT));
            let origin = ui.min_rect().min;
            let first = (viewport.left() / pitch).floor().max(0.0) as usize;
            let last = ((viewport.right() / pitch).ceil() as usize).min(count);
            for index in first..last {
                state.library.need(index);
                let rect = Rect::from_min_size(
                    origin + vec2(index as f32 * pitch, 0.0),
                    vec2(CELL_WIDTH, CELL_HEIGHT),
                );
                let Some(row) = state.library.row(index) else {
                    ui.painter().rect_filled(rect, 3.0, theme::PANEL_DEEP);
                    continue;
                };
                darkroom.show_row(row);
                let selected = state.library.is_selected(row.variant);
                let result = cell(ui, rect, row, darkroom, focus == Some(index), selected, state);
                // The menu acts on the selection, so a photo that's right-clicked has to be in it.
                if result.clicked || result.right_clicked || result.drag_started {
                    clicked = Some(index);
                }
                if result.double_clicked {
                    opened = Some(index);
                }
                wants_remove |= result.wants_remove;
                wants_turn = result.wants_turn.or(wants_turn);
                menu_choice = result.menu_choice.or(menu_choice);
                wants_export = result.wants_export.or(wants_export);
            }
            if focus != last_scrolled {
                if let Some(index) = focus {
                    let rect = Rect::from_min_size(
                        origin + vec2(index as f32 * pitch, 0.0),
                        vec2(CELL_WIDTH, CELL_HEIGHT),
                    );
                    ui.scroll_to_rect(rect, None);
                }
                ui.data_mut(|data| data.insert_temp(scroll_id, focus));
            }
        });
    if let Some(index) = clicked {
        state.library.click(index, click_kind(modifiers));
    }
    if let Some(index) = opened {
        state.library.select(index);
        state.apply(Action::ShowDevelop);
    }
    if wants_remove {
        state.ask_to_remove_selection();
    }
    if let Some(turn) = wants_turn {
        state.apply(Action::Turn(turn));
    }
    if let Some(choice) = menu_choice {
        photo_menu::apply(state, choice);
    }
    if let Some(action) = wants_export {
        state.apply(action);
    }
}
