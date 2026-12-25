//! The top of the Masks panel: the menu of kinds of mask, the list of masks, and the
//! components of the selected one.

use crate::{
    state::{
        AppState,
        local::{MaskAction, MaskKind, component_name},
    },
    ui::{
        mask_icons::{self, MaskIcon},
        theme,
        widgets::controls::subheading,
    },
};
use eframe::egui::{
    self, Align2, Color32, Id, Key, Rect, Response, Role, Sense, TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use unlight_recipe::{MaskComponent, MaskShape};

const ROW: f32 = 28.0;
const SMALL_ROW: f32 = 24.0;
const ICON_SIZE: f32 = 22.0;
const CELL: f32 = 30.0;

/// What a row's menu or buttons asked for, done after the list is drawn.
enum RowAction {
    Select(usize),
    Toggle(usize, bool),
    Rename(usize),
    Duplicate(usize, bool),
    Invert(usize),
    Move(usize, bool),
    Delete(usize),
}

fn icon_hit(ui: &mut Ui, rect: Rect, id: Id, icon: MaskIcon, label: &str, lit: bool) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    if response.hovered() {
        ui.painter().rect_filled(rect.shrink(1.0), 3.0, theme::PANEL_HOVER);
    }
    let color = if lit || response.hovered() { theme::TEXT } else { theme::TEXT_FAINT };
    mask_icons::paint(ui.painter(), rect, icon, color);
    response.on_hover_text(label)
}

fn cell_rects(rect: Rect, from_right: f32) -> Rect {
    Rect::from_min_size(
        pos2(rect.right() - from_right - ICON_SIZE, rect.center().y - ICON_SIZE * 0.5),
        vec2(ICON_SIZE, ICON_SIZE),
    )
}

/// The kinds of mask as a grid of icon and name, two across. Returns the one clicked.
fn kind_grid(ui: &mut Ui, state: &mut AppState, adding: bool) -> Option<MaskKind> {
    let gap = theme::GRID;
    let width = (ui.available_width() - gap) / 2.0;
    let kinds: Vec<MaskKind> = MaskKind::ALL
        .into_iter()
        .filter(|kind| !(adding && kind.is_ai()))
        .filter(|kind| cfg!(feature = "ai") || !kind.is_ai())
        .collect();
    let mut chosen = None;
    for pair in kinds.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for kind in pair {
                if kind_cell(ui, state, *kind, width) {
                    chosen = Some(*kind);
                }
            }
        });
        ui.add_space(gap);
    }
    chosen
}

#[cfg(feature = "ai")]
fn needs_download(state: &mut AppState, kind: MaskKind) -> Option<bool> {
    let task = crate::ui::ai_tools::task_of(kind)?;
    let status = state.ai.status(task);
    Some(status == crate::ai_tools::ToolStatus::NeedsModel)
}

#[cfg(not(feature = "ai"))]
fn needs_download(_: &mut AppState, _: MaskKind) -> Option<bool> {
    None
}

fn kind_cell(ui: &mut Ui, state: &mut AppState, kind: MaskKind, width: f32) -> bool {
    let usable = !kind.is_ai() || state.edit().is_some();
    let (rect, response) = ui.allocate_exact_size(vec2(width, CELL), Sense::click());
    let label = if kind.is_ai() { format!("Select {}", kind.name()) } else { kind.name().to_owned() };
    response.widget_info(|| WidgetInfo::labeled(Role::Button, usable, &label));
    let fill = if response.hovered() && usable { theme::PANEL_HOVER } else { theme::PANEL_DEEP };
    ui.painter().rect_filled(rect, 4.0, fill);
    let tint = if usable { theme::TEXT_DIM } else { theme::TEXT_FAINT };
    let icon = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(ICON_SIZE, ICON_SIZE));
    mask_icons::paint(ui.painter(), icon, MaskIcon::Kind(kind), tint);
    ui.painter().text(
        pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        kind.name(),
        theme::body(),
        if response.hovered() && usable { theme::TEXT } else { tint },
    );
    if needs_download(state, kind) == Some(true) {
        ui.painter().text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "Get",
            theme::small(),
            theme::TEXT_FAINT,
        );
    }
    response.clicked() && usable
}

pub fn start_kind(state: &mut AppState, kind: MaskKind) {
    if kind.is_ai() {
        #[cfg(feature = "ai")]
        {
            state.local.ai_kind = Some(kind);
            let variant = state.edit().map(|edit| edit.variant);
            crate::ui::ai_tools::choose(&mut state.ai, kind, variant);
        }
    } else {
        state.choose_mask_kind(kind);
    }
}

fn menu_title(action: MaskAction) -> &'static str {
    match action {
        MaskAction::New => "Create New Mask",
        MaskAction::Add => "Add to Mask",
        MaskAction::Subtract => "Subtract from Mask",
    }
}

fn pick_from_menu(ui: &mut Ui, state: &mut AppState) {
    let adding = state.local.mask_action != MaskAction::New;
    if let Some(kind) = kind_grid(ui, state, adding) {
        start_kind(state, kind);
    }
}

/// A full-width flat button with a plus, which opens the menu.
fn new_mask_button(ui: &mut Ui, open: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), open, "New Mask"));
    let fill = if open {
        theme::PANEL_RAISED
    } else if response.hovered() {
        theme::PANEL_HOVER
    } else {
        theme::PANEL_DEEP
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    let icon = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(ICON_SIZE, ICON_SIZE));
    mask_icons::paint(ui.painter(), icon, MaskIcon::Plus, theme::TEXT_DIM);
    ui.painter().text(
        pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        "New Mask",
        theme::body(),
        theme::TEXT,
    );
    response.clicked()
}

/// The menu for starting a mask: always open with no masks yet, a button after that.
pub fn new_mask(ui: &mut Ui, state: &mut AppState) {
    let any = state.edit().is_some_and(|edit| !edit.recipe.masks.is_empty());
    if !any {
        state.local.mask_action = MaskAction::New;
        subheading(ui, menu_title(MaskAction::New));
        ui.add_space(theme::GRID);
        pick_from_menu(ui, state);
        return;
    }
    let showing = state.local.menu_open && state.local.mask_action == MaskAction::New;
    if new_mask_button(ui, showing) {
        state.local.menu_open = !showing;
        state.local.mask_action = MaskAction::New;
    }
    if showing {
        ui.add_space(theme::GRID * 2.0);
        pick_from_menu(ui, state);
    }
}

fn rename_id(index: usize) -> Id {
    Id::NULL.with(("rename mask", index))
}

/// The name, or a field to change it while that's going on. Returns the new name on commit.
fn name_cell(ui: &mut Ui, rect: Rect, index: usize, name: &str, color: Color32) -> Option<String> {
    let id = rename_id(index);
    let editing = ui.data(|data| data.get_temp::<String>(id));
    let Some(mut text) = editing else {
        ui.painter()
            .text(rect.left_center(), Align2::LEFT_CENTER, name, theme::body(), color);
        return None;
    };
    let field = ui.put(
        rect,
        TextEdit::singleline(&mut text)
            .font(theme::body())
            .frame(egui::Frame::new().fill(theme::PANEL_DEEP).corner_radius(3))
            .margin(egui::Margin::symmetric(4, 2)),
    );
    if !field.has_focus() && !field.lost_focus() {
        field.request_focus();
    }
    let escaped = ui.input(|input| input.key_pressed(Key::Escape));
    if field.lost_focus() || escaped {
        ui.data_mut(|data| data.remove::<String>(id));
        return (!escaped).then_some(text);
    }
    ui.data_mut(|data| data.insert_temp(id, text));
    None
}

fn menu_items(ui: &mut Ui, index: usize, count: usize, picked: &mut Option<RowAction>) {
    let mut item = |ui: &mut Ui, label: &str, action: RowAction| {
        if ui.button(label).clicked() {
            *picked = Some(action);
            ui.close();
        }
    };
    item(ui, "Rename", RowAction::Rename(index));
    item(ui, "Duplicate", RowAction::Duplicate(index, false));
    item(ui, "Invert", RowAction::Invert(index));
    item(ui, "Duplicate and Invert", RowAction::Duplicate(index, true));
    if index > 0 {
        item(ui, "Move Up", RowAction::Move(index, false));
    }
    if index + 1 < count {
        item(ui, "Move Down", RowAction::Move(index, true));
    }
    item(ui, "Delete", RowAction::Delete(index));
}

struct RowView<'a> {
    index: usize,
    count: usize,
    name: &'a str,
    enabled: bool,
    selected: bool,
    icon: MaskIcon,
}

fn mask_row(ui: &mut Ui, view: &RowView<'_>, state: &mut AppState, picked: &mut Option<RowAction>) {
    let RowView { index, count, name, enabled, selected, icon } = *view;
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    row.widget_info(|| WidgetInfo::selected(Role::ListItem, true, selected, name));
    if selected {
        ui.painter().rect_filled(rect, 4.0, theme::PANEL_RAISED);
        let bar = Rect::from_min_max(rect.left_top() + vec2(0.0, 5.0), rect.left_bottom() + vec2(2.0, -5.0));
        ui.painter().rect_filled(bar, 1.0, theme::ACCENT);
    } else if row.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::PANEL_HOVER);
    }
    if row.hovered() {
        state.local.hover_mask = Some(index);
    }
    let eye = Rect::from_min_size(rect.left_top() + vec2(4.0, 3.0), vec2(ICON_SIZE, ICON_SIZE));
    let label = format!("Show {name}");
    let eye_icon = if enabled { MaskIcon::Eye } else { MaskIcon::EyeOff };
    let toggle = ui.interact(eye, row.id.with("eye"), Sense::click());
    toggle.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, enabled, &label));
    let eye_color = if enabled { theme::TEXT_DIM } else { theme::TEXT_FAINT };
    mask_icons::paint(ui.painter(), eye, eye_icon, if toggle.hovered() { theme::TEXT } else { eye_color });
    let toggle = toggle.on_hover_text(if enabled { "Hide mask" } else { "Show mask" });
    let kind_rect = eye.translate(vec2(ICON_SIZE + 2.0, 0.0));
    mask_icons::paint(ui.painter(), kind_rect, icon, theme::TEXT_FAINT);

    let more_rect = cell_rects(rect, 4.0);
    let more = ui.interact(more_rect, row.id.with("more"), Sense::click());
    more.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name} menu")));
    if more.hovered() || row.hovered() || selected {
        let color = if more.hovered() { theme::TEXT } else { theme::TEXT_FAINT };
        mask_icons::paint(ui.painter(), more_rect, MaskIcon::More, color);
    }
    egui::Popup::menu(&more).show(|ui| menu_items(ui, index, count, picked));
    row.context_menu(|ui| menu_items(ui, index, count, picked));

    let text = Rect::from_min_max(
        pos2(kind_rect.right() + 6.0, rect.top()),
        pos2(more_rect.left() - 2.0, rect.bottom()),
    );
    let color = if enabled { theme::TEXT } else { theme::TEXT_FAINT };
    if let Some(new_name) = name_cell(ui, text, index, name, color) {
        state.rename_mask(index, &new_name);
    }
    let renaming = ui.data(|data| data.get_temp::<String>(rename_id(index)).is_some());
    if toggle.clicked() {
        *picked = Some(RowAction::Toggle(index, !enabled));
    } else if row.double_clicked() && !renaming {
        *picked = Some(RowAction::Rename(index));
    } else if row.clicked() && !more.hovered() && !renaming {
        *picked = Some(RowAction::Select(index));
    }
}

fn perform(state: &mut AppState, ui: &Ui, action: RowAction) {
    match action {
        RowAction::Select(index) => state.select_mask(index),
        RowAction::Toggle(index, on) => state.set_mask_enabled(index, on),
        RowAction::Rename(index) => {
            let name = state
                .edit()
                .and_then(|edit| edit.recipe.masks.get(index))
                .map(|mask| mask.name.clone())
                .unwrap_or_default();
            state.select_mask(index);
            ui.data_mut(|data| data.insert_temp(rename_id(index), name));
        }
        RowAction::Duplicate(index, inverted) => state.duplicate_mask_at(index, inverted),
        RowAction::Invert(index) => state.invert_mask_at(index),
        RowAction::Move(index, down) => state.move_mask(index, down),
        RowAction::Delete(index) => state.delete_mask_at(index),
    }
}

fn icon_of(masks: &[unlight_recipe::Mask], index: usize) -> MaskIcon {
    masks[index]
        .components
        .iter()
        .find(|component| component.shape != crate::state::local::whole_frame().shape)
        .map_or(MaskIcon::Kind(MaskKind::Brush), |component| mask_icons::for_shape(&component.shape))
}

/// One row for each mask. The one under the pointer is shown on the photo.
pub fn list(ui: &mut Ui, state: &mut AppState) {
    state.local.hover_mask = None;
    let Some(edit) = state.edit() else {
        return;
    };
    let rows: Vec<(String, bool, MaskIcon)> = edit
        .recipe
        .masks
        .iter()
        .enumerate()
        .map(|(index, mask)| (mask.name.clone(), mask.enabled, icon_of(&edit.recipe.masks, index)))
        .collect();
    if rows.is_empty() {
        return;
    }
    let current = state.current_mask_index();
    let count = rows.len();
    let mut picked = None;
    ui.add_space(theme::GRID * 2.0);
    for (index, (name, enabled, icon)) in rows.iter().enumerate() {
        ui.push_id(index, |ui| {
            let view = RowView { index, count, name, enabled: *enabled, selected: current == Some(index), icon: *icon };
            mask_row(ui, &view, state, &mut picked);
            if current == Some(index) {
                components(ui, state, index);
            }
        });
        ui.add_space(2.0);
    }
    if let Some(action) = picked {
        perform(state, ui, action);
    }
}

fn component_row(ui: &mut Ui, state: &mut AppState, mask: usize, index: usize, part: &MaskComponent) {
    let name = component_name(part);
    let selected = state.current_component() == Some(index);
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), SMALL_ROW), Sense::click());
    let label = format!("{name} component");
    row.widget_info(|| WidgetInfo::selected(Role::ListItem, true, selected, &label));
    if selected {
        ui.painter().rect_filled(rect, 4.0, theme::PANEL_HOVER);
    } else if row.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::PANEL_DEEP);
    }
    let icon = Rect::from_min_size(rect.left_top() + vec2(8.0, 1.0), vec2(ICON_SIZE, ICON_SIZE));
    mask_icons::paint(ui.painter(), icon, mask_icons::for_shape(&part.shape), theme::TEXT_DIM);
    ui.painter().text(
        pos2(icon.right() + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        theme::small(),
        if selected { theme::TEXT } else { theme::TEXT_DIM },
    );

    let mut slot = 4.0;
    let trash = cell_rects(rect, slot);
    slot += ICON_SIZE;
    let delete = icon_hit(ui, trash, row.id.with("delete"), MaskIcon::Trash, &format!("Delete {name}"), false);
    let can_invert = matches!(part.shape, MaskShape::Radial { .. } | MaskShape::Raster { .. } | MaskShape::Linear { .. });
    let mut invert = None;
    if can_invert {
        let spot = cell_rects(rect, slot);
        slot += ICON_SIZE;
        invert = Some(icon_hit(ui, spot, row.id.with("invert"), MaskIcon::Invert, &format!("Invert {name}"), false));
    }
    let sign = cell_rects(rect, slot);
    let sign_icon = if part.subtract { MaskIcon::Minus } else { MaskIcon::Plus };
    let sign_tip = if part.subtract { "Subtracts from the mask" } else { "Adds to the mask" };
    let flip = (index > 0).then(|| icon_hit(ui, sign, row.id.with("sign"), sign_icon, sign_tip, part.subtract));

    if delete.clicked() {
        state.delete_component(mask, index);
    } else if invert.is_some_and(|response| response.clicked()) {
        state.invert_component(mask, index);
    } else if let Some(flip) = flip
        && flip.clicked()
    {
        state.set_component_subtract(mask, index, !part.subtract);
    } else if row.clicked() {
        state.select_component(index);
    }
}

fn components(ui: &mut Ui, state: &mut AppState, mask: usize) {
    let Some(parts) = state.current_mask().map(|mask| mask.components.clone()) else {
        return;
    };
    ui.add_space(theme::GRID);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.vertical(|ui| {
            for (index, part) in parts.iter().enumerate() {
                ui.push_id(("component", index), |ui| component_row(ui, state, mask, index, part));
            }
            ui.add_space(theme::GRID);
            add_buttons(ui, state);
        });
    });
    ui.add_space(theme::GRID);
}

fn add_buttons(ui: &mut Ui, state: &mut AppState) {
    let gap = theme::GRID;
    let width = (ui.available_width() - gap) / 2.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (action, label, icon) in [
            (MaskAction::Add, "Add", MaskIcon::Plus),
            (MaskAction::Subtract, "Subtract", MaskIcon::Minus),
        ] {
            let open = state.local.menu_open && state.local.mask_action == action;
            let (rect, response) = ui.allocate_exact_size(vec2(width, theme::ROW_HEIGHT), Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, label));
            let fill = if open {
                theme::PANEL_RAISED
            } else if response.hovered() {
                theme::PANEL_HOVER
            } else {
                theme::PANEL_DEEP
            };
            ui.painter().rect_filled(rect, 4.0, fill);
            let spot = Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(ICON_SIZE, ICON_SIZE));
            mask_icons::paint(ui.painter(), spot, icon, theme::TEXT_DIM);
            ui.painter().text(
                pos2(rect.left() + 28.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                theme::body(),
                theme::TEXT,
            );
            if response.clicked() {
                state.local.menu_open = !open;
                state.local.mask_action = action;
            }
        }
    });
    if state.local.menu_open && state.local.mask_action != MaskAction::New {
        ui.add_space(theme::GRID * 2.0);
        subheading(ui, menu_title(state.local.mask_action));
        ui.add_space(theme::GRID);
        pick_from_menu(ui, state);
    }
}
