use super::{PanelContext, param};
use crate::{
    state::edit::PhotoEdit,
    ui::widgets::{
        controls::subheading,
        slider::{Reveals, Spec},
    },
};
use eframe::egui::Ui;

const AMOUNT: Spec = Spec::amount("Amount", 150.0)
    .named("Sharpening Amount")
    .reveals(Reveals::Luminance);
const RADIUS: Spec = Spec::range("Radius", 0.5, 3.0)
    .named("Sharpening Radius")
    .decimals(1, 0.1)
    .reveals(Reveals::Halo);
const DETAIL: Spec = Spec::amount("Detail", 100.0)
    .named("Sharpening Detail")
    .reveals(Reveals::Halo);
const MASKING: Spec = Spec::amount("Masking", 100.0)
    .named("Sharpening Masking")
    .reveals(Reveals::SharpenMask);
const LUMINANCE: Spec = Spec::amount("Luminance", 100.0).named("Luminance Noise").reveals(Reveals::Fine);
const LUMINANCE_DETAIL: Spec = Spec::amount("Detail", 100.0).named("Luminance Detail").reveals(Reveals::Fine);
const LUMINANCE_CONTRAST: Spec = Spec::amount("Contrast", 100.0).named("Luminance Contrast").reveals(Reveals::Fine);
const COLOR: Spec = Spec::amount("Color", 100.0).named("Color Noise").reveals(Reveals::Fine);
const COLOR_DETAIL: Spec = Spec::amount("Detail", 100.0).named("Color Detail").reveals(Reveals::Fine);
const SMOOTHNESS: Spec = Spec::amount("Smoothness", 100.0).named("Color Smoothness").reveals(Reveals::Fine);

/// Opens the AI Denoise dialog. Left out of the build without the models.
#[cfg(feature = "ai")]
fn denoise_button(ui: &mut Ui, context: &mut PanelContext<'_>) {
    use super::PanelRequest;
    use crate::ui::{theme, widgets::controls::text_button};
    ui.add_space(theme::GRID);
    let width = ui.available_width();
    if text_button(ui, "Denoise\u{2026}", false, width)
        .on_hover_text("Remove noise with an AI model into a new photo")
        .clicked()
    {
        context.request = Some(PanelRequest::Denoise);
    }
    ui.add_space(theme::GRID);
}

#[cfg(not(feature = "ai"))]
fn denoise_button(_ui: &mut Ui, _context: &mut PanelContext<'_>) {}

pub fn show(ui: &mut Ui, edit: &mut PhotoEdit, context: &mut PanelContext<'_>) {
    subheading(ui, "Sharpening");
    param(ui, edit, &AMOUNT, |recipe| &mut recipe.detail.sharpening.amount);
    param(ui, edit, &RADIUS, |recipe| &mut recipe.detail.sharpening.radius);
    param(ui, edit, &DETAIL, |recipe| &mut recipe.detail.sharpening.detail);
    param(ui, edit, &MASKING, |recipe| &mut recipe.detail.sharpening.masking);
    subheading(ui, "Noise Reduction");
    denoise_button(ui, context);
    param(ui, edit, &LUMINANCE, |recipe| {
        &mut recipe.detail.noise_reduction.luminance
    });
    param(ui, edit, &LUMINANCE_DETAIL, |recipe| {
        &mut recipe.detail.noise_reduction.luminance_detail
    });
    param(ui, edit, &LUMINANCE_CONTRAST, |recipe| {
        &mut recipe.detail.noise_reduction.luminance_contrast
    });
    param(ui, edit, &COLOR, |recipe| {
        &mut recipe.detail.noise_reduction.color
    });
    param(ui, edit, &COLOR_DETAIL, |recipe| {
        &mut recipe.detail.noise_reduction.color_detail
    });
    param(ui, edit, &SMOOTHNESS, |recipe| {
        &mut recipe.detail.noise_reduction.color_smoothness
    });
}
