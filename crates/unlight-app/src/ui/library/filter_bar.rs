//! The filter bar above the grid. Every control edits the library's filter directly, so what
//! it shows and what's on screen can't disagree.

use crate::{
    state::{AppState, DateForm, dates::date_span, library::next_flag_filter},
    ui::{
        filmstrip::label_color,
        theme,
        widgets::{
            controls::{bare_dropdown, icon_button, text_button},
            icons::{self, Icon},
        },
    },
};
use eframe::egui::{self, Frame, Panel, Rect, Role, Sense, TextEdit, Ui, WidgetInfo, pos2, vec2};
use unlight_catalog::{
    Comparison, DateRange, Filter, Flag, KeywordId, Label, PhotoStatus, RatingFilter, SortKey,
};

const STAR_SPACING: f32 = 15.0;
const SORT_KEYS: [(SortKey, &str); 6] = [
    (SortKey::CaptureTime, "Capture Time"),
    (SortKey::FileName, "File Name"),
    (SortKey::Rating, "Rating"),
    (SortKey::EditTime, "Edit Time"),
    (SortKey::ImportOrder, "Import Order"),
    (SortKey::Camera, "Camera"),
];
const COMPARISONS: [(Comparison, &str); 3] =
    [(Comparison::GreaterOrEqual, "≥"), (Comparison::Equal, "="), (Comparison::LessOrEqual, "≤")];
const EDIT_STATES: [(Option<bool>, &str); 3] = [(None, "Edit State"), (Some(true), "Edited"), (Some(false), "Unedited")];
const STATUSES: [(Option<PhotoStatus>, &str); 4] = [
    (None, "Any Status"),
    (Some(PhotoStatus::Available), "Available"),
    (Some(PhotoStatus::Missing), "Missing"),
    (Some(PhotoStatus::Unsupported), "Unsupported"),
];

fn text_search(ui: &mut Ui, filter: &mut Filter) {
    let mut text = filter.text.clone().unwrap_or_default();
    let field = TextEdit::singleline(&mut text)
        .desired_width(120.0)
        .hint_text("Search");
    if ui.add(field).changed() {
        filter.text = (!text.trim().is_empty()).then_some(text);
    }
}

fn rating_stars(ui: &mut Ui, filter: &mut Filter) {
    let current = filter.rating.map_or(0, |rating| rating.value);
    let (rect, response) =
        ui.allocate_exact_size(vec2(STAR_SPACING * 5.0, theme::ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Slider, true, "Minimum rating"));
    let hovered = response
        .hover_pos()
        .map(|pos| ((pos.x - rect.left()) / STAR_SPACING).ceil() as u8);
    if response.clicked()
        && let Some(stars) = hovered
    {
        filter.rating = (stars != current).then_some(RatingFilter {
            comparison: Comparison::GreaterOrEqual,
            value: stars.min(5),
        });
    }
    for star in 1..=5u8 {
        let center = pos2(
            rect.left() + (f32::from(star) - 0.5) * STAR_SPACING,
            rect.center().y,
        );
        let lit = star <= hovered.unwrap_or(current);
        let color = if lit { theme::TEXT } else { theme::TRACK };
        icons::star(ui.painter(), center, 5.0, color);
    }
    let _ = response.on_hover_text("Show this rating and above");
}

/// Switches the rating filter between "at least", "exactly" and "at most".
fn rating_comparison(ui: &mut Ui, filter: &mut Filter) {
    let Some(rating) = filter.rating.as_mut() else {
        return;
    };
    bare_dropdown(ui, "Rating test", &mut rating.comparison, &COMPARISONS, 44.0);
}

fn flag_chips(ui: &mut Ui, filter: &mut Filter) {
    let chips = [
        (Flag::Pick, Icon::Flag, "Picks"),
        (Flag::Reject, Icon::Close, "Rejected"),
    ];
    for (flag, icon, label) in chips {
        if icon_button(ui, icon, label, filter.flag == Some(flag)).clicked() {
            filter.flag = next_flag_filter(filter.flag, flag);
        }
    }
}

/// Colour labels combine: picking two shows photos with either. The first swatch is for
/// photos with no label at all.
fn label_swatches(ui: &mut Ui, filter: &mut Filter) {
    let any = filter.labels.is_empty();
    for label in [Label::None, Label::Red, Label::Yellow, Label::Green, Label::Blue, Label::Purple] {
        let (rect, response) = ui.allocate_exact_size(vec2(16.0, theme::ROW_HEIGHT), Sense::click());
        let selected = filter.labels.contains(&label);
        let name = if label == Label::None { "No label" } else { crate::state::library::label_name(label) };
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
        if response.clicked() {
            if selected {
                filter.labels.retain(|each| *each != label);
            } else {
                filter.labels.push(label);
            }
        }
        let swatch = Rect::from_center_size(rect.center(), vec2(12.0, 12.0));
        let alpha = if selected || any { 1.0 } else { 0.35 };
        match label_color(label) {
            Some(color) => {
                ui.painter().rect_filled(swatch, 2.0, color.gamma_multiply(alpha));
            }
            None => {
                let outline = (1.0, theme::TRACK.gamma_multiply(alpha + 0.5));
                ui.painter().rect_stroke(swatch, 2.0, outline, egui::StrokeKind::Inside);
            }
        }
        if selected {
            ui.painter().rect_stroke(swatch.expand(1.5), 3.0, (1.0, theme::TEXT), egui::StrokeKind::Inside);
        }
        response.on_hover_text(name);
    }
}

/// How many of the bar's own controls are narrowing the view. The sidebar's choices of
/// folder, collection or catalog view don't count.
pub fn active_controls(filter: &Filter) -> usize {
    [
        filter.text.is_some(),
        filter.rating.is_some(),
        filter.flag.is_some(),
        filter.label.is_some() || !filter.labels.is_empty(),
        filter.camera.is_some(),
        filter.lens.is_some(),
        filter.keyword.is_some(),
        filter.captured.is_some(),
        filter.edited.is_some(),
    ]
    .into_iter()
    .filter(|on| *on)
    .count()
}

/// The filter with the bar's controls reset and the sidebar's choices kept.
pub fn cleared(filter: &Filter) -> Filter {
    Filter {
        folder: filter.folder,
        collection: filter.collection,
        status: filter.status,
        last_import: filter.last_import,
        no_keywords: filter.no_keywords,
        edited_since: filter.edited_since,
        show_stacked: filter.show_stacked,
        ..Filter::default()
    }
}

fn text_dropdown(
    ui: &mut Ui,
    name: &'static str,
    value: &mut Option<String>,
    choices: &[String],
    width: f32,
) {
    let mut options: Vec<(Option<String>, &str)> = vec![(None, name)];
    options.extend(
        choices
            .iter()
            .map(|choice| (Some(choice.clone()), choice.as_str())),
    );
    bare_dropdown(ui, name, value, &options, width);
}

fn keyword_dropdown(ui: &mut Ui, value: &mut Option<KeywordId>, keywords: &[unlight_catalog::Keyword]) {
    let mut options: Vec<(Option<KeywordId>, &str)> = vec![(None, "Keyword")];
    options.extend(
        keywords
            .iter()
            .map(|keyword| (Some(keyword.id), keyword.name.as_str())),
    );
    bare_dropdown(ui, "Keyword", value, &options, 88.0);
}

/// Dates stay as typed while they don't parse, and only reach the filter once they do.
fn date_fields(ui: &mut Ui, form: &mut DateForm, filter: &mut Filter) {
    let from = ui.add(
        TextEdit::singleline(&mut form.from)
            .desired_width(72.0)
            .hint_text("From"),
    );
    let until = ui.add(
        TextEdit::singleline(&mut form.until)
            .desired_width(72.0)
            .hint_text("To"),
    );
    if from.changed() || until.changed() {
        filter.captured = parse_dates(form);
    }
}

fn parse_dates(form: &DateForm) -> Option<DateRange> {
    let from = date_span(&form.from).map(|span| span.0);
    let until = date_span(&form.until).map(|span| span.1);
    (from.is_some() || until.is_some()).then_some(DateRange { from, until })
}

/// Status and order, which sit with the view controls under the grid.
pub fn sort_controls(ui: &mut Ui, state: &mut AppState) {
    let mut filter = state.library.filter().clone();
    let mut sort = state.library.sort();
    bare_dropdown(ui, "Status", &mut filter.status, &STATUSES, 96.0);
    bare_dropdown(ui, "Sort", &mut sort.key, &SORT_KEYS, 104.0);
    let icon = if sort.descending {
        Icon::SortDown
    } else {
        Icon::SortUp
    };
    if icon_button(ui, icon, "Reverse the order", false).clicked() {
        sort.descending = !sort.descending;
    }
    state.library.set_filter(filter);
    state.library.set_sort(sort);
    let advance = text_button(ui, "Auto-advance", state.auto_advance, 96.0)
        .on_hover_text("Move to the next photo after rating or flagging. Shift with a rating or flag key does it once.");
    if advance.clicked() {
        state.auto_advance = !state.auto_advance;
    }
}

pub fn show(ui: &mut Ui, state: &mut AppState) {
    let frame = Frame::new()
        .fill(theme::PANEL)
        .inner_margin(egui::Margin::symmetric(8, 4));
    Panel::top("library filter")
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            let mut filter = state.library.filter().clone();
            let mut cleared_form = false;
            ui.horizontal_wrapped(|ui| {
                let lists = &state.lists;
                let form = &mut state.date_form;
                ui.spacing_mut().item_spacing = vec2(theme::GRID * 1.5, theme::GRID);
                text_search(ui, &mut filter);
                rating_stars(ui, &mut filter);
                rating_comparison(ui, &mut filter);
                flag_chips(ui, &mut filter);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    label_swatches(ui, &mut filter);
                });
                text_dropdown(ui, "Camera", &mut filter.camera, &lists.cameras, 88.0);
                text_dropdown(ui, "Lens", &mut filter.lens, &lists.lenses, 88.0);
                keyword_dropdown(ui, &mut filter.keyword, &lists.keywords);
                date_fields(ui, form, &mut filter);
                bare_dropdown(ui, "Edit State", &mut filter.edited, &EDIT_STATES, 84.0);
                let had = active_controls(&filter);
                if had > 0 {
                    let text = format!("{had} active");
                    ui.label(egui::RichText::new(text).font(theme::small()).color(theme::ACCENT));
                    if text_button(ui, "Clear", false, 52.0).on_hover_text("Remove every filter in this bar").clicked() {
                        filter = cleared(&filter);
                        cleared_form = true;
                    }
                }
            });
            if cleared_form {
                state.date_form = DateForm::default();
            }
            state.library.set_filter(filter);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bars_own_controls_count_as_active() {
        let mut filter = Filter { last_import: true, ..Filter::default() };
        assert_eq!(active_controls(&filter), 0);
        filter.labels = vec![Label::Red, Label::None];
        filter.edited = Some(false);
        assert_eq!(active_controls(&filter), 2);
    }

    #[test]
    fn clearing_keeps_the_sidebars_view() {
        let filter = Filter {
            last_import: true,
            text: Some("x".into()),
            rating: Some(RatingFilter { comparison: Comparison::Equal, value: 2 }),
            ..Filter::default()
        };
        let cleared = cleared(&filter);
        assert!(cleared.last_import);
        assert_eq!(active_controls(&cleared), 0);
    }

    #[test]
    fn half_typed_dates_leave_the_filter_alone() {
        let form = DateForm {
            from: "202".into(),
            until: String::new(),
        };
        assert_eq!(
            parse_dates(&form).and_then(|range| range.from),
            date_span("202").map(|span| span.0)
        );
        let form = DateForm {
            from: "soon".into(),
            until: "later".into(),
        };
        assert_eq!(parse_dates(&form), None);
    }

    #[test]
    fn a_range_runs_to_the_end_of_its_last_day() {
        let form = DateForm {
            from: "2024-03-01".into(),
            until: "2024-03-31".into(),
        };
        let range = parse_dates(&form).unwrap();
        assert_eq!(range.until, date_span("2024-04-01").map(|span| span.0));
    }
}
