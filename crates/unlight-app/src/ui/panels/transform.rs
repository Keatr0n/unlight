use super::{PanelContext, param};
use crate::{
    state::edit::{PhotoEdit, Step},
    ui::{
        theme,
        widgets::{
            controls::text_button,
            slider::{Reveals, Slider, Spec},
        },
    },
};
use eframe::egui::{Layout, Ui, vec2};
use unlight_recipe::{Orientation, Transform, Upright};

const VERTICAL: Spec = Spec::bipolar("Vertical", 100.0).reveals(Reveals::Nothing);
const HORIZONTAL: Spec = Spec::bipolar("Horizontal", 100.0).reveals(Reveals::Nothing);
const ROTATE: Spec = Spec::bipolar("Rotate", 10.0).decimals(1, 0.1).suffix("°").reveals(Reveals::Nothing);
const ASPECT: Spec = Spec::bipolar("Aspect", 100.0).reveals(Reveals::Nothing);
const SCALE: Spec = Spec::range("Scale", 50.0, 150.0).decimals(0, 1.0).suffix("%").reveals(Reveals::Nothing);
const OFFSET_X: Spec = Spec::bipolar("X Offset", 100.0).reveals(Reveals::Nothing);
const OFFSET_Y: Spec = Spec::bipolar("Y Offset", 100.0).reveals(Reveals::Nothing);

const UPRIGHT: [(Upright, &str); 6] = [
    (Upright::Off, "Off"),
    (Upright::Auto, "Auto"),
    (Upright::Guided, "Guided"),
    (Upright::Level, "Level"),
    (Upright::Vertical, "Vertical"),
    (Upright::Full, "Full"),
];

/// Vertical and Auto follow what is vertical on screen, so on a turned photo they only count
/// as chosen when they work along the axis that is vertical now.
fn is_selected(transform: &Transform, mode: Upright, orientation: Orientation) -> bool {
    let follows_vertical = matches!(mode, Upright::Vertical | Upright::Auto);
    transform.upright == mode && (!follows_vertical || transform.upright_sideways == orientation.swaps_axes())
}

/// A slider that reads along the photo's displayed axes while the recipe keeps the sensor's,
/// so recipes saved before this render as they did.
fn displayed(
    ui: &mut Ui,
    edit: &mut PhotoEdit,
    orientation: Orientation,
    spec: &Spec,
    field: fn(&mut Transform) -> &mut f32,
) {
    let mut shown = edit.recipe.transform.as_displayed(orientation);
    let default = *field(&mut Transform::default().as_displayed(orientation));
    let result = Slider::new(spec, field(&mut shown), default).show(ui);
    if let Some(step) = result.change {
        let text = spec.format(*field(&mut shown));
        edit.recipe.transform = shown.from_displayed(orientation);
        edit.note(spec.name, text, step);
    }
}

fn upright_buttons(ui: &mut Ui, edit: &mut PhotoEdit, context: &mut PanelContext<'_>) {
    let width = ui.available_width();
    let columns = 3;
    let gap = theme::GRID;
    let button = (width - gap * (columns as f32 - 1.0)) / columns as f32;
    for row in UPRIGHT.chunks(columns) {
        let height = theme::ROW_HEIGHT;
        ui.allocate_ui_with_layout(
            vec2(width, height),
            Layout::left_to_right(eframe::egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (mode, label) in row {
                    let selected = is_selected(&edit.recipe.transform, *mode, context.orientation);
                    if text_button(ui, label, selected, button).clicked() {
                        if *mode == Upright::Guided {
                            context.draw_guides = true;
                        } else if !selected {
                            let sideways = matches!(mode, Upright::Vertical | Upright::Auto)
                                && context.orientation.swaps_axes();
                            edit.recipe.transform.upright = *mode;
                            edit.recipe.transform.upright_sideways = sideways;
                            edit.note("Upright", *label, Step::New);
                        }
                    }
                }
            },
        );
        ui.add_space(gap);
    }
}

pub fn show(ui: &mut Ui, edit: &mut PhotoEdit, context: &mut PanelContext<'_>) {
    upright_buttons(ui, edit, context);
    ui.add_space(theme::GRID);
    let orientation = context.orientation;
    displayed(ui, edit, orientation, &VERTICAL, |t| &mut t.vertical);
    displayed(ui, edit, orientation, &HORIZONTAL, |t| &mut t.horizontal);
    displayed(ui, edit, orientation, &ROTATE, |t| &mut t.rotate);
    displayed(ui, edit, orientation, &ASPECT, |t| &mut t.aspect);
    param(ui, edit, &SCALE, |recipe| &mut recipe.transform.scale);
    displayed(ui, edit, orientation, &OFFSET_X, |t| &mut t.offset_x);
    displayed(ui, edit, orientation, &OFFSET_Y, |t| &mut t.offset_y);
}
