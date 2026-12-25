//! The settings half of the export dialog: one collapsible section per concern, in Lightroom's
//! order. Everything edits an `ExportConfig`; the sections know nothing of presets or queues.

use super::export_controls::{
    chip, choice, number_row, path_row, percent_slider, row, slider_f32, text_row, whole_slider,
};
use crate::{
    export_checks,
    export_plan::Place,
    export_prefs::ExportConfig,
    state::{export::ExportForm, transfer::ExportFormat},
    ui::{
        theme,
        widgets::{
            controls::{SectionHeader, bare_dropdown, check_row, note, section},
            slider::Spec,
        },
    },
};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::path::PathBuf;
use unlight_output::{
    Anchor, AvifDepth, BitDepth, ChromaSubsampling, CollisionPolicy, Fit, ImageMetadata, JpegEffort, JxlMode,
    MetadataPolicy, OutputSharpening, OutputSpace, ResizeMode, ResizeSettings, SharpenAmount, SharpenMedia,
    TiffCompression, WatermarkSettings, WatermarkSource,
};

const DEFAULT_LONG_EDGE: u32 = 2048;
const DEFAULT_PPI: u32 = 300;
const DEFAULT_SIZE_LIMIT_KB: u32 = 1000;
const PREVIEW_SIZE: egui::Vec2 = vec2(176.0, 110.0);
const ANCHOR_CELL: f32 = 22.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormatChoice {
    Render(ExportFormat),
    Original,
}

const FORMATS: [(FormatChoice, &str); 6] = [
    (FormatChoice::Render(ExportFormat::Jpeg), "JPEG"),
    (FormatChoice::Render(ExportFormat::Tiff), "TIFF"),
    (FormatChoice::Render(ExportFormat::Png), "PNG"),
    (FormatChoice::Render(ExportFormat::JpegXl), "JPEG XL"),
    (FormatChoice::Render(ExportFormat::Avif), "AVIF"),
    (FormatChoice::Original, "Original (raw + XMP)"),
];
const SPACES: [(OutputSpace, &str); 4] = [
    (OutputSpace::Srgb, "sRGB"),
    (OutputSpace::DisplayP3, "Display P3"),
    (OutputSpace::AdobeRgb, "Adobe RGB"),
    (OutputSpace::ProPhoto, "ProPhoto RGB"),
];
const COLLISIONS: [(CollisionPolicy, &str); 3] = [
    (CollisionPolicy::Unique, "Add a number to the new file"),
    (CollisionPolicy::Overwrite, "Overwrite the old file"),
    (CollisionPolicy::Skip, "Skip the photo"),
];
const POLICIES: [(MetadataPolicy, &str); 3] = [
    (MetadataPolicy::All, "All metadata"),
    (MetadataPolicy::CopyrightOnly, "Copyright and creator only"),
    (MetadataPolicy::None, "None"),
];
const MEDIA: [(SharpenMedia, &str); 3] = [
    (SharpenMedia::Screen, "Screen"),
    (SharpenMedia::Matte, "Matte paper"),
    (SharpenMedia::Glossy, "Glossy paper"),
];
const AMOUNTS: [(SharpenAmount, &str); 3] = [
    (SharpenAmount::Low, "Low"),
    (SharpenAmount::Standard, "Standard"),
    (SharpenAmount::High, "High"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SizeKind {
    LongEdge,
    ShortEdge,
    Exact,
    Megapixels,
    Percent,
}

const SIZE_KINDS: [(SizeKind, &str); 5] = [
    (SizeKind::LongEdge, "Long edge"),
    (SizeKind::ShortEdge, "Short edge"),
    (SizeKind::Exact, "Width and height"),
    (SizeKind::Megapixels, "Megapixels"),
    (SizeKind::Percent, "Percentage"),
];
const FITS: [(Fit, &str); 3] = [
    (Fit::Contain, "Fit inside"),
    (Fit::Cover, "Fill and crop"),
    (Fit::Stretch, "Stretch"),
];

fn size_kind(mode: ResizeMode) -> SizeKind {
    match mode {
        ResizeMode::LongEdge(_) => SizeKind::LongEdge,
        ResizeMode::ShortEdge(_) => SizeKind::ShortEdge,
        ResizeMode::Exact { .. } => SizeKind::Exact,
        ResizeMode::Megapixels(_) => SizeKind::Megapixels,
        ResizeMode::Percent(_) => SizeKind::Percent,
    }
}

fn default_mode(kind: SizeKind) -> ResizeMode {
    match kind {
        SizeKind::LongEdge => ResizeMode::LongEdge(DEFAULT_LONG_EDGE),
        SizeKind::ShortEdge => ResizeMode::ShortEdge(1080),
        SizeKind::Exact => ResizeMode::Exact { width: 1920, height: 1080, fit: Fit::Contain },
        SizeKind::Megapixels => ResizeMode::Megapixels(2.0),
        SizeKind::Percent => ResizeMode::Percent(50.0),
    }
}

/// What the sections ask the app to do, which they can't do themselves.
#[derive(Default)]
pub struct Requests {
    pub browse_folder: bool,
    pub browse_font: bool,
    pub browse_watermark_image: bool,
}

/// What the sections show about the focused photo.
pub struct Focus<'a> {
    /// The photo's size after its crop, before any resize.
    pub source: Option<[u32; 2]>,
    /// Stands in for each photo when showing what a file name template makes.
    pub example: &'a ImageMetadata,
    pub recent_folders: &'a [String],
}

fn open_section(
    ui: &mut Ui,
    open: &mut bool,
    title: &str,
    switch: Option<bool>,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let header = SectionHeader { title, open: *open, enabled: switch, modified: false };
    let events = section(ui, &header, body);
    if events.toggled {
        *open = !*open;
    }
    if events.switched {
        *open = true;
    }
    events.switched
}

pub fn show(ui: &mut Ui, form: &mut ExportForm, focus: &Focus<'_>, requests: &mut Requests) {
    let mut open = form.open;
    let original = form.config.original;
    let config = &mut form.config;

    open_section(ui, &mut open[0], "Export Location", None, |ui| {
        location(ui, config, focus, requests);
    });
    if !original {
        open_section(ui, &mut open[1], "File Naming", None, |ui| naming(ui, config, focus));
    }
    open_section(ui, &mut open[2], "File Settings", None, |ui| file_settings(ui, config));
    if !original {
        let on = config.settings.resize.is_some();
        let switched = open_section(ui, &mut open[3], "Image Sizing", Some(on), |ui| sizing(ui, config, focus));
        if switched {
            config.settings.resize = (!on).then_some(ResizeSettings {
                mode: ResizeMode::LongEdge(DEFAULT_LONG_EDGE),
                allow_upscale: false,
            });
        }
        let on = config.settings.sharpening.is_some();
        let switched = open_section(ui, &mut open[4], "Output Sharpening", Some(on), |ui| sharpening(ui, config));
        if switched {
            config.settings.sharpening = (!on).then_some(OutputSharpening {
                media: SharpenMedia::Screen,
                amount: SharpenAmount::Standard,
            });
        }
        open_section(ui, &mut open[5], "Metadata", None, |ui| metadata(ui, config));
        let on = config.settings.watermark.is_some();
        let switched =
            open_section(ui, &mut open[6], "Watermark", Some(on), |ui| watermark(ui, config, requests));
        if switched {
            config.settings.watermark = (!on).then(|| default_watermark(config));
        }
    }
    form.open = open;
}

fn default_watermark(config: &ExportConfig) -> WatermarkSettings {
    let text = [&config.attribution.copyright, &config.attribution.creator]
        .into_iter()
        .find(|text| !text.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| "© Your name".to_owned());
    WatermarkSettings {
        source: WatermarkSource::Text {
            text,
            font: export_checks::system_font().unwrap_or_default(),
            color: [255, 255, 255],
        },
        anchor: Anchor::BottomRight,
        opacity: 0.6,
        scale: 0.2,
        inset: 0.02,
    }
}

fn location(ui: &mut Ui, config: &mut ExportConfig, focus: &Focus<'_>, requests: &mut Requests) {
    let location = &mut config.location;
    choice(
        ui,
        "Export to",
        &mut location.place,
        &[(Place::Chosen, "Chosen folder"), (Place::SameAsOriginal, "Same folder as original")],
    );
    if location.place == Place::Chosen {
        let browse = path_row(ui, "Folder", &mut location.folder, "Where the files go");
        requests.browse_folder |= browse;
        if !focus.recent_folders.is_empty() {
            row(ui, "Recent", |ui| {
                let width = ui.available_width();
                egui::ComboBox::from_id_salt("recent-export-folders")
                    .selected_text("Pick a recent folder")
                    .width(width)
                    .show_ui(ui, |ui| {
                        for folder in focus.recent_folders {
                            if ui.selectable_label(*folder == location.folder, folder).clicked() {
                                location.folder.clone_from(folder);
                            }
                        }
                    });
            });
        }
        check_row(ui, &mut location.create_missing, "Make the folder if it doesn't exist");
    }
    check_row(ui, &mut location.use_subfolder, "Put in a subfolder");
    if location.use_subfolder {
        text_row(ui, "Subfolder", &mut location.subfolder, "{year}-{month}");
        note(ui, "A file name template, so {year}, {camera} or {text} make a folder each.");
    }
    check_row(ui, &mut location.open_after, "Show the folder when finished");
}

/// Where in `text` (a character index) something typed at the cursor goes: the cursor, or the
/// end when the field never had one.
fn insertion_point(text: &str, cursor: Option<usize>) -> usize {
    cursor.map_or_else(|| text.chars().count(), |cursor| cursor.min(text.chars().count()))
}

/// Puts `piece` into `text` at the cursor of the text field `id` and leaves the cursor after it.
fn insert_at_cursor(ctx: &egui::Context, id: egui::Id, text: &mut String, piece: &str) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let cursor = state.cursor.char_range().map(|range| range.primary.index.0.min(range.secondary.index.0));
    let at = insertion_point(text, cursor);
    let byte = text.char_indices().nth(at).map_or(text.len(), |(byte, _)| byte);
    text.insert_str(byte, piece);
    let after = egui::text::CCursor::new(at + piece.chars().count());
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(after)));
    state.store(ctx, id);
}

fn naming(ui: &mut Ui, config: &mut ExportConfig, focus: &Focus<'_>) {
    let settings = &mut config.settings;
    let template = text_row(ui, "Template", &mut settings.filename_template, "{name}");
    row(ui, "Add", |ui| {
        ui.spacing_mut().item_spacing = vec2(theme::GRID, theme::GRID);
        ui.horizontal_wrapped(|ui| {
            for (token, hint) in unlight_output::FILENAME_TOKENS {
                if chip(ui, &format!("{{{token}}}"), hint) {
                    insert_at_cursor(ui.ctx(), template.id, &mut settings.filename_template, &format!("{{{token}}}"));
                }
            }
        });
    });
    ui.add_space(theme::GRID);
    let example = ImageMetadata {
        sequence: config.naming.start_number,
        custom_text: Some(config.naming.custom_text.clone()).filter(|text| !text.is_empty()),
        ..focus.example.clone()
    };
    match unlight_output::render_name(&settings.filename_template, &example) {
        Ok(stem) => {
            let line = format!("Example: {stem}.{}", settings.format.extension());
            row(ui, "", |ui| ui.label(RichText::new(line).color(theme::TEXT)));
        }
        Err(error) => {
            row(ui, "", |ui| ui.label(RichText::new(error.to_string()).color(theme::ERROR)));
        }
    }
    number_row(ui, "Start number", "", &mut config.naming.start_number, (0, 999_999));
    text_row(ui, "Custom text", &mut config.naming.custom_text, "What {text} stands for");
    row(ui, "If it exists", |ui| {
        let width = ui.available_width();
        bare_dropdown(ui, "collision", &mut settings.collision, &COLLISIONS, width);
    });
}

fn format_choice(config: &ExportConfig) -> FormatChoice {
    if config.original {
        FormatChoice::Original
    } else {
        FormatChoice::Render(ExportFormat::of(&config.settings.format))
    }
}

fn file_settings(ui: &mut Ui, config: &mut ExportConfig) {
    let current = format_choice(config);
    let mut picked = current;
    row(ui, "Format", |ui| {
        let width = ui.available_width();
        bare_dropdown(ui, "export-format", &mut picked, &FORMATS, width);
    });
    if picked != current {
        match picked {
            FormatChoice::Original => config.original = true,
            FormatChoice::Render(format) => {
                config.original = false;
                config.settings.format = format.default_settings();
                config.settings.max_file_kb = None;
            }
        }
    }
    if config.original {
        note(ui, "Copies the raw file as it is, with an XMP sidecar holding the current edit.");
        return;
    }
    format_options(ui, config);
    row(ui, "Colour space", |ui| {
        let width = ui.available_width();
        bare_dropdown(ui, "export-space", &mut config.settings.color_space, &SPACES, width);
    });
}

fn format_options(ui: &mut Ui, config: &mut ExportConfig) {
    use unlight_output::FormatSettings as F;
    let settings = &mut config.settings;
    match &mut settings.format {
        F::Jpeg(jpeg) => {
            whole_slider(ui, "Quality", &mut jpeg.quality, (0, 100), 92);
            choice(
                ui,
                "Chroma",
                &mut jpeg.subsampling,
                &[(ChromaSubsampling::Yuv444, "4:4:4 (sharpest)"), (ChromaSubsampling::Yuv420, "4:2:0 (smaller)")],
            );
            choice(
                ui,
                "Effort",
                &mut jpeg.effort,
                &[(JpegEffort::Fast, "Fast"), (JpegEffort::Smallest, "Smallest file")],
            );
            let mut limited = settings.max_file_kb.is_some();
            if check_row(ui, &mut limited, "Limit the file size").clicked() {
                settings.max_file_kb = limited.then_some(DEFAULT_SIZE_LIMIT_KB);
            }
            if let Some(limit) = &mut settings.max_file_kb {
                number_row(ui, "Largest file", "KB", limit, (10, 1_000_000));
                note(ui, "Lowers the quality of each photo until it fits. This is slower.");
            }
        }
        F::Tiff(tiff) => {
            choice(ui, "Bit depth", &mut tiff.depth, &[(BitDepth::Eight, "8 bit"), (BitDepth::Sixteen, "16 bit")]);
            choice(
                ui,
                "Compression",
                &mut tiff.compression,
                &[(TiffCompression::Deflate, "Deflate"), (TiffCompression::None, "None")],
            );
        }
        F::Png(png) => {
            choice(ui, "Bit depth", &mut png.depth, &[(BitDepth::Eight, "8 bit"), (BitDepth::Sixteen, "16 bit")]);
        }
        F::JpegXl(jxl) => jxl_options(ui, jxl),
        F::Avif(avif) => {
            whole_slider(ui, "Quality", &mut avif.quality, (0, 100), 70);
            choice(
                ui,
                "Bit depth",
                &mut avif.depth,
                &[(AvifDepth::Eight, "8 bit"), (AvifDepth::Ten, "10 bit"), (AvifDepth::Twelve, "12 bit")],
            );
            whole_slider(ui, "Speed", &mut avif.speed, (0, 10), 6);
            note(ui, "Speed 0 is slowest and smallest, 10 is fastest.");
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JxlKind {
    Lossless,
    Quality,
    Distance,
}

fn jxl_options(ui: &mut Ui, jxl: &mut unlight_output::JxlSettings) {
    let mut kind = match jxl.mode {
        JxlMode::Lossless { .. } => JxlKind::Lossless,
        JxlMode::Quality(_) => JxlKind::Quality,
        JxlMode::Distance(_) => JxlKind::Distance,
    };
    let before = kind;
    choice(
        ui,
        "Mode",
        &mut kind,
        &[(JxlKind::Lossless, "Lossless"), (JxlKind::Quality, "Quality"), (JxlKind::Distance, "Distance")],
    );
    if kind != before {
        jxl.mode = match kind {
            JxlKind::Lossless => JxlMode::Lossless { depth: BitDepth::Sixteen },
            JxlKind::Quality => JxlMode::Quality(90),
            JxlKind::Distance => JxlMode::Distance(1.0),
        };
    }
    match &mut jxl.mode {
        JxlMode::Lossless { depth } => {
            choice(ui, "Bit depth", depth, &[(BitDepth::Eight, "8 bit"), (BitDepth::Sixteen, "16 bit")]);
        }
        JxlMode::Quality(quality) => {
            whole_slider(ui, "Quality", quality, (0, 100), 90);
        }
        JxlMode::Distance(distance) => {
            let spec = Spec::range("Distance", 0.0, 25.0).decimals(1, 0.1);
            slider_f32(ui, &spec, distance, 1.0);
            note(ui, "1 is visually lossless. Lower is better and larger.");
        }
    }
    whole_slider(ui, "Effort", &mut jxl.effort, (1, 9), 5);
}

fn sizing(ui: &mut Ui, config: &mut ExportConfig, focus: &Focus<'_>) {
    let Some(resize) = &mut config.settings.resize else {
        note(ui, "Turn this on to resize the photos.");
        return;
    };
    let mut kind = size_kind(resize.mode);
    let before = kind;
    row(ui, "Resize to fit", |ui| {
        let width = ui.available_width();
        bare_dropdown(ui, "size-kind", &mut kind, &SIZE_KINDS, width);
    });
    if kind != before {
        resize.mode = default_mode(kind);
    }
    match &mut resize.mode {
        ResizeMode::LongEdge(edge) | ResizeMode::ShortEdge(edge) => {
            number_row(ui, "Pixels", "px", edge, (1, 100_000));
        }
        ResizeMode::Exact { width, height, fit } => {
            number_row(ui, "Width", "px", width, (1, 100_000));
            number_row(ui, "Height", "px", height, (1, 100_000));
            choice(ui, "Fit", fit, &FITS);
        }
        ResizeMode::Megapixels(amount) => {
            number_row(ui, "Size", "MP", amount, (0.01, 1000.0));
        }
        ResizeMode::Percent(percent) => {
            number_row(ui, "Size", "%", percent, (1.0, 1000.0));
        }
    }
    let mut keep = !resize.allow_upscale;
    if check_row(ui, &mut keep, "Don't enlarge").clicked() {
        resize.allow_upscale = !keep;
    }
    if let Some([width, height]) = focus.source {
        let (out_width, out_height) = export_checks::output_dimensions(config, width, height);
        note(ui, &format!("This photo comes out at {out_width} × {out_height} px."));
    }
    ppi(ui, config);
}

fn ppi(ui: &mut Ui, config: &mut ExportConfig) {
    let settings = &mut config.settings;
    let mut on = settings.ppi.is_some();
    if check_row(ui, &mut on, "Write a resolution").clicked() {
        settings.ppi = on.then_some(DEFAULT_PPI);
    }
    if let Some(ppi) = &mut settings.ppi {
        number_row(ui, "Resolution", "pixels per inch", ppi, (1, 10_000));
        note(ui, "Only print workflows read this. It doesn't change the pixels.");
    }
}

fn sharpening(ui: &mut Ui, config: &mut ExportConfig) {
    let Some(sharpening) = &mut config.settings.sharpening else {
        note(ui, "Turn this on to sharpen for screen or paper after resizing.");
        return;
    };
    row(ui, "Sharpen for", |ui| {
        let width = ui.available_width();
        bare_dropdown(ui, "sharpen-media", &mut sharpening.media, &MEDIA, width);
    });
    choice(ui, "Amount", &mut sharpening.amount, &AMOUNTS);
}

fn metadata(ui: &mut Ui, config: &mut ExportConfig) {
    let settings = &mut config.settings;
    row(ui, "Include", |ui| {
        let width = ui.available_width();
        bare_dropdown(ui, "metadata-policy", &mut settings.metadata.policy, &POLICIES, width);
    });
    ui.add_enabled_ui(settings.metadata.policy == MetadataPolicy::All, |ui| {
        check_row(ui, &mut settings.metadata.strip_location, "Remove location information");
    });
    text_row(ui, "Creator", &mut config.attribution.creator, "Left alone when empty");
    text_row(ui, "Copyright", &mut config.attribution.copyright, "Left alone when empty");
    if settings.metadata.policy == MetadataPolicy::None {
        note(ui, "Creator and copyright are not written when metadata is off.");
    }
}

fn watermark(ui: &mut Ui, config: &mut ExportConfig, requests: &mut Requests) {
    let Some(mark) = &mut config.settings.watermark else {
        note(ui, "Turn this on to stamp text or a logo on each photo.");
        return;
    };
    let mut text_mode = matches!(mark.source, WatermarkSource::Text { .. });
    let before = text_mode;
    choice(ui, "Source", &mut text_mode, &[(true, "Text"), (false, "Image")]);
    if text_mode != before {
        mark.source = if text_mode {
            WatermarkSource::Text {
                text: "© Your name".into(),
                font: export_checks::system_font().unwrap_or_default(),
                color: [255, 255, 255],
            }
        } else {
            WatermarkSource::Image { path: PathBuf::new() }
        };
    }
    match &mut mark.source {
        WatermarkSource::Text { text, font, color } => {
            text_row(ui, "Text", text, "What to stamp");
            let mut path = font.display().to_string();
            if path_row(ui, "Font file", &mut path, "A .ttf or .otf file") {
                requests.browse_font = true;
            }
            *font = PathBuf::from(path);
            row(ui, "Colour", |ui| ui.color_edit_button_srgb(color));
        }
        WatermarkSource::Image { path } => {
            let mut text = path.display().to_string();
            if path_row(ui, "PNG file", &mut text, "A PNG, with transparency if it has any") {
                requests.browse_watermark_image = true;
            }
            *path = PathBuf::from(text);
        }
    }
    percent_slider(ui, "Opacity", &mut mark.opacity, (0.0, 1.0), 0.6);
    percent_slider(ui, "Size", &mut mark.scale, (0.02, 1.0), 0.2);
    percent_slider(ui, "Inset", &mut mark.inset, (0.0, 0.2), 0.02);
    ui.add_space(theme::GRID);
    row(ui, "Place", |ui| {
        anchor_grid(ui, &mut mark.anchor);
        watermark_preview(ui, mark);
    });
}

const ANCHORS: [[Anchor; 3]; 3] = [
    [Anchor::TopLeft, Anchor::Top, Anchor::TopRight],
    [Anchor::Left, Anchor::Center, Anchor::Right],
    [Anchor::BottomLeft, Anchor::Bottom, Anchor::BottomRight],
];

fn anchor_grid(ui: &mut Ui, anchor: &mut Anchor) {
    let size = vec2(ANCHOR_CELL * 3.0, ANCHOR_CELL * 3.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    for (y, line) in ANCHORS.iter().enumerate() {
        for (x, cell) in line.iter().enumerate() {
            let area = Rect::from_min_size(
                rect.min + vec2(x as f32, y as f32) * ANCHOR_CELL,
                vec2(ANCHOR_CELL, ANCHOR_CELL),
            )
            .shrink(2.0);
            let response = ui.interact(area, ui.scope_id().with(("anchor", x, y)), Sense::click());
            let selected = *anchor == *cell;
            let fill = if selected {
                theme::ACCENT
            } else if response.hovered() {
                theme::PANEL_RAISED
            } else {
                theme::PANEL_DEEP
            };
            ui.painter().rect_filled(area, 3.0, fill);
            if response.clicked() {
                *anchor = *cell;
            }
        }
    }
}

fn anchor_position(anchor: Anchor, frame: Rect, size: egui::Vec2, inset: f32) -> egui::Pos2 {
    let (column, line) = match anchor {
        Anchor::TopLeft => (0.0, 0.0),
        Anchor::Top => (0.5, 0.0),
        Anchor::TopRight => (1.0, 0.0),
        Anchor::Left => (0.0, 0.5),
        Anchor::Center => (0.5, 0.5),
        Anchor::Right => (1.0, 0.5),
        Anchor::BottomLeft => (0.0, 1.0),
        Anchor::Bottom => (0.5, 1.0),
        Anchor::BottomRight => (1.0, 1.0),
    };
    let margin = inset * frame.width().min(frame.height());
    let room = frame.shrink(margin).size() - size;
    pos2(
        frame.left() + margin + room.x.max(0.0) * column,
        frame.top() + margin + room.y.max(0.0) * line,
    )
}

/// A thumbnail of where and how big the stamp lands, close enough to judge by.
fn watermark_preview(ui: &mut Ui, mark: &WatermarkSettings) {
    ui.add_space(theme::GRID * 3.0);
    let (frame, _) = ui.allocate_exact_size(PREVIEW_SIZE, Sense::hover());
    let painter = ui.painter_at(frame);
    painter.rect_filled(frame, 4.0, Color32::from_gray(0x3c));
    painter.rect_filled(
        Rect::from_min_max(frame.left_center(), frame.right_bottom()),
        4.0,
        Color32::from_gray(0x56),
    );
    painter.rect_stroke(frame, 4.0, Stroke::new(1.0, theme::TRACK), StrokeKind::Inside);
    let alpha = (mark.opacity.clamp(0.0, 1.0) * 255.0) as u8;
    let target_width = mark.scale.clamp(0.02, 1.0) * frame.width();
    match &mark.source {
        WatermarkSource::Text { text, color, .. } => {
            let shown = if text.is_empty() { " " } else { text.as_str() };
            let colour = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], alpha);
            let probe = painter.layout_no_wrap(shown.to_owned(), FontId::proportional(20.0), colour);
            let size = (20.0 * target_width / probe.size().x.max(1.0)).clamp(3.0, 60.0);
            let galley = painter.layout_no_wrap(shown.to_owned(), FontId::proportional(size), colour);
            let at = anchor_position(mark.anchor, frame, galley.size(), mark.inset);
            painter.galley(at, galley, colour);
        }
        WatermarkSource::Image { .. } => {
            let size = vec2(target_width, target_width * 0.35);
            let at = anchor_position(mark.anchor, frame, size, mark.inset);
            let area = Rect::from_min_size(at, size);
            let colour = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
            painter.rect_stroke(area, 2.0, Stroke::new(1.0, colour), StrokeKind::Inside);
            painter.text(area.center(), Align2::CENTER_CENTER, "logo", FontId::proportional(8.0), colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_goes_where_the_cursor_is_and_at_the_end_when_there_was_none() {
        assert_eq!(insertion_point("abcd", Some(2)), 2);
        assert_eq!(insertion_point("abcd", None), 4);
        assert_eq!(insertion_point("abcd", Some(99)), 4);
        assert_eq!(insertion_point("é€x", None), 3, "it counts characters, not bytes");
    }

    #[test]
    fn inserting_at_the_cursor_moves_it_past_the_token() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("template");
        let mut text = "IMG_{seq}".to_owned();

        insert_at_cursor(&ctx, id, &mut text, "{date}");
        assert_eq!(text, "IMG_{seq}{date}", "a field that was never focused takes it at the end");

        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(4))));
        state.store(&ctx, id);
        insert_at_cursor(&ctx, id, &mut text, "é");
        insert_at_cursor(&ctx, id, &mut text, "-");
        assert_eq!(text, "IMG_é-{seq}{date}");
    }
}
