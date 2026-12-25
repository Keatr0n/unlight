//! Application state and the logic that changes it. Nothing here draws or touches a database:
//! changes to the catalog leave as `Write`s, so all of it runs in plain unit tests.

pub mod clipboard;
pub mod crop;
pub mod dates;
pub mod denoise;
pub mod edit;
pub mod export;
pub mod guides;
pub mod history;
pub mod library;
pub mod local;
pub mod merge;
pub mod organise;
pub mod profiles;
pub mod proof;
pub mod rules;
pub mod sections;
pub mod session;
pub mod transfer;
pub mod view;
pub mod white_balance;
pub mod write;

use crate::action::{Action, turn_label};
use clipboard::{CopiedSettings, SettingSelection, narrow_preset, partial_recipe};
use crop::{AspectLock, CropRect, CropTool, fit_ratio};
use edit::{PhotoEdit, Step};
use library::Library;
use local::LocalTools;
use proof::ProofState;
use rules::SmartEditor;
use sections::Section;
use session::Session;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use crate::export_prefs::{ExportConfig, ExportPrefs};
use export::{ExportForm, ExportQueue};
use transfer::{ImportPhase, ImportState, count_of};
use unlight_catalog::{
    Collection, CollectionId, Filter, Flag, Folder, FolderFilter, FolderId, Keyword, KeywordId, Label, LibraryRow, Photo, PhotoId,
    PhotoStatus, Preset, PresetId, VariantId,
};
use unlight_recipe::{Crop, GuideLine, Recipe, Upright};
use view::{Orientation, ViewState, Zoom};
use write::Write;

const STATUS_SECONDS: f64 = 2.5;
/// Neighbours kept decoded either side of the current photo.
const DECODE_REACH: usize = 1;
/// Photos beyond the decoded ones whose raws are unpacked into memory, the way you're going.
const WARM_AHEAD: usize = 4;
/// And the way you came, where the last few are the likeliest to be wanted again.
const WARM_BEHIND: usize = 2;
/// Neighbours whose previews are kept ready, so stepping to them is instant.
const PREVIEW_REACH: usize = 3;
/// Edits kept in memory. Everything is in the catalog, this just keeps stepping back cheap.
const MAX_EDITS: usize = 64;
pub const MAX_GUIDES: usize = 4;
pub const SURVEY_LIMIT: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Module {
    Library,
    #[default]
    Develop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryView {
    #[default]
    Grid,
    Loupe,
    Compare,
    Survey,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    None,
    Crop,
    Guides,
    Heal,
    Masks,
    RedEye,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compare {
    #[default]
    Off,
    Split,
    SideBySide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lights {
    #[default]
    On,
    Dim,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    Black,
    #[default]
    Dark,
    Medium,
    Light,
}

impl Backdrop {
    pub const ALL: [Self; 4] = [Self::Black, Self::Dark, Self::Medium, Self::Light];

    pub fn name(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::Dark => "Dark Grey",
            Self::Medium => "Medium Grey",
            Self::Light => "Light Grey",
        }
    }

    /// Grey level of the area around the photo.
    pub fn level(self) -> u8 {
        match self {
            Self::Black => 0,
            Self::Dark => 26,
            Self::Medium => 64,
            Self::Light => 118,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panels {
    pub left: bool,
    pub right: bool,
    pub filmstrip: bool,
    pub top: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            left: true,
            right: true,
            filmstrip: true,
            top: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    CopySettings,
    SavePreset { name: String, group: String },
    ApplyPresetPart(PresetId),
    NewCollection { name: String },
    NewSet { name: String, parent: Option<CollectionId> },
    SmartCollection,
    Import,
    Export,
    PhotoMerge,
    Denoise,
    RemovePhotos { variants: Vec<VariantId> },
    RemoveFolder { folder: FolderId, name: String },
    Shortcuts,
    /// Refine or delete the rejected photos.
    RemoveRejected { trash: bool, variants: Vec<VariantId>, hidden: usize, source: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub text: String,
    pub kind: StatusKind,
    /// A button on the message, for what it is about.
    pub action: Option<StatusAction>,
    expires: f64,
}

/// What a status message's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusAction {
    /// Selects this photo in the library.
    Show(VariantId),
}

/// Requests the state can't carry out itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    SetFullscreen(bool),
    /// Opens the folder chooser for the given dialog.
    ChooseFolder(FolderUse),
    StartImport {
        root: PathBuf,
        focus: Option<PathBuf>,
    },
    CancelImport,
    /// Stops a run, or takes it off the queue if it hasn't started.
    CancelExport(u64),
    /// Runs the photos of a run that failed again.
    RetryExport(u64),
    /// Shows a folder in the file manager.
    RevealFolder(PathBuf),
    StartMerge,
    CancelMerge,
    /// Queues the photos in the Denoise dialog, with the recipes they start from.
    StartDenoise,
    ConstrainCrop,
    SelectAll,
    /// Lists the rejects in the current source and opens the dialog for them.
    CountRejects,
    /// Opens the folder, or the folder a file is in, in the system file manager.
    ShowInFileManager(PathBuf),
    AutoTone,
    RescanProfiles,
    OpenProfileFolder,
    SearchProofProfiles,
    ChooseProofProfile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderUse {
    Import,
    Export,
    /// Not a folder: the font file for a text watermark.
    ExportFont,
    /// Not a folder: the PNG for an image watermark.
    ExportWatermark,
}

/// Where a photo's raw decode stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DecodeState {
    #[default]
    Pending,
    Ready,
    Failed(String),
}

/// What the catalog lists for the panels and pickers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogLists {
    pub folders: Vec<Folder>,
    pub collections: Vec<Collection>,
    pub keywords: Vec<Keyword>,
    pub presets: Vec<Preset>,
    pub cameras: Vec<String>,
    pub lenses: Vec<String>,
    /// Photos whose sidecar changed on disk while the catalog had changes of its own.
    pub sidecar_conflicts: Vec<PhotoId>,
    pub collection_counts: HashMap<CollectionId, u64>,
    pub keyword_counts: HashMap<KeywordId, u64>,
    pub catalog_counts: CatalogCounts,
    /// Where `B` sends photos, if not the Quick Collection.
    pub target_collection: Option<CollectionId>,
}

/// The sizes of the built-in views in the Catalog section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogCounts {
    pub all: u64,
    pub quick: u64,
    pub last_import: u64,
    pub recently_edited: u64,
    pub unflagged: u64,
    pub no_keywords: u64,
    pub missing: u64,
    pub rejected: u64,
}

/// The dates typed into the filter bar, kept as typed while they don't parse yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DateForm {
    pub from: String,
    pub until: String,
}

pub struct AppState {
    pub module: Module,
    pub library_view: LibraryView,
    pub library: Library,
    pub edits: HashMap<VariantId, PhotoEdit>,
    pub lists: CatalogLists,
    pub sources: organise::SourcesState,
    /// The focused photo's file details.
    pub photo: Option<Photo>,
    pub keywords: Vec<Keyword>,
    /// With several photos selected, how many carry each of `keywords`. Empty for one photo.
    pub keyword_coverage: HashMap<KeywordId, usize>,
    pub view: ViewState,
    pub tool: Tool,
    pub crop_tool: CropTool,
    pub local: LocalTools,
    pub compare: Compare,
    /// Divider position in split view, 0..1 across the photo.
    pub split: f32,
    pub clipping: bool,
    pub proof: ProofState,
    pub panels: Panels,
    pub lights: Lights,
    pub backdrop: Backdrop,
    pub dialog: Option<Dialog>,
    pub copy_selection: SettingSelection,
    pub clipboard: Option<CopiedSettings>,
    pub open_sections: HashSet<Section>,
    pub decode: HashMap<PathBuf, DecodeState>,
    pub effects: Vec<Effect>,
    #[cfg(feature = "ai")]
    pub ai: crate::ai_tools::AiTools,
    pub writes: Vec<Write>,
    pub lists_pending: bool,
    /// Move to the next photo after rating or flagging.
    pub auto_advance: bool,
    lists_wanted: bool,
    pub now: f64,
    pub gesture_active: bool,
    pub device_lost: bool,
    pub import: ImportState,
    pub export_form: Option<ExportForm>,
    pub export: ExportQueue,
    /// Remembered between runs, and saved by the app whenever it changes.
    pub export_prefs: ExportPrefs,
    pub merge_form: Option<merge::MergeForm>,
    pub merge_run: Option<merge::MergeRun>,
    pub denoise_form: Option<denoise::DenoiseForm>,
    pub denoise_run: Option<denoise::DenoiseRun>,
    #[cfg(feature = "ai")]
    pub denoise: crate::denoise::Denoiser,
    pub smart_editor: Option<SmartEditor>,
    pub date_form: DateForm,
    pub keyword_entry: String,
    pub collection_name: String,
    /// Width of a grid cell in points.
    pub grid_cell: f32,
    /// Columns the grid laid out last frame, for arrow keys.
    pub grid_columns: usize,
    /// A preset under the pointer, shown on the photo without being applied.
    pub preview_recipe: Option<Box<Recipe>>,
    status: Option<Status>,
    fullscreen: bool,
    last_compare: Compare,
    crop_on_entry: Option<Crop>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            module: Module::default(),
            library_view: LibraryView::default(),
            library: Library::new(),
            edits: HashMap::new(),
            lists: CatalogLists::default(),
            sources: Default::default(),
            photo: None,
            keywords: Vec::new(),
            keyword_coverage: HashMap::new(),
            view: ViewState::default(),
            tool: Tool::default(),
            crop_tool: CropTool::default(),
            local: LocalTools::default(),
            compare: Compare::default(),
            split: 0.5,
            clipping: false,
            proof: ProofState::default(),
            panels: Panels::default(),
            lights: Lights::default(),
            backdrop: Backdrop::default(),
            dialog: None,
            copy_selection: SettingSelection::default(),
            clipboard: None,
            open_sections: HashSet::from([Section::Basic, Section::ToneCurve]),
            decode: HashMap::new(),
            effects: Vec::new(),
            #[cfg(feature = "ai")]
            ai: Default::default(),
            writes: Vec::new(),
            lists_pending: false,
            auto_advance: false,
            lists_wanted: false,
            now: 0.0,
            gesture_active: false,
            device_lost: false,
            import: ImportState::default(),
            export_form: None,
            export: ExportQueue::default(),
            export_prefs: ExportPrefs::default(),
            merge_form: None,
            merge_run: None,
            denoise_form: None,
            denoise_run: None,
            #[cfg(feature = "ai")]
            denoise: Default::default(),
            smart_editor: None,
            date_form: DateForm::default(),
            keyword_entry: String::new(),
            collection_name: String::new(),
            grid_cell: 196.0,
            grid_columns: 1,
            preview_recipe: None,
            status: None,
            fullscreen: false,
            last_compare: Compare::Split,
            crop_on_entry: None,
        }
    }
}

impl AppState {
    pub fn notify(&mut self, text: impl Into<String>) {
        self.set_status(text, StatusKind::Info);
    }

    /// A message with a button.
    pub fn notify_with(&mut self, text: impl Into<String>, action: StatusAction) {
        self.set_status(text, StatusKind::Info);
        if let Some(status) = &mut self.status {
            status.action = Some(action);
        }
    }

    /// Does what the status message's button says.
    pub fn run_status_action(&mut self) {
        let Some(StatusAction::Show(variant)) = self.status.take().and_then(|status| status.action)
        else {
            return;
        };
        self.library.select_variant(variant);
    }

    pub fn report_error(&mut self, text: impl Into<String>) {
        self.set_status(text, StatusKind::Error);
    }

    fn set_status(&mut self, text: impl Into<String>, kind: StatusKind) {
        let seconds = if kind == StatusKind::Error {
            STATUS_SECONDS * 3.0
        } else {
            STATUS_SECONDS
        };
        self.status = Some(Status {
            text: text.into(),
            kind,
            action: None,
            expires: self.now + seconds,
        });
    }

    /// The current status message, if it's still fresh.
    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref().filter(|status| status.expires > self.now)
    }

    /// Seconds until the status message goes away, so the UI can wake up for it.
    pub fn status_time_left(&self) -> Option<f64> {
        self.status().map(|status| status.expires - self.now)
    }

    pub fn focused(&self) -> Option<&LibraryRow> {
        self.library.focused()
    }

    pub fn edit(&self) -> Option<&PhotoEdit> {
        self.edits.get(&self.focused()?.variant)
    }

    pub fn edit_mut(&mut self) -> Option<&mut PhotoEdit> {
        let id = self.focused()?.variant;
        self.edits.get_mut(&id)
    }

    /// Keeps an edit in memory. Older ones can go: they're in the catalog already.
    pub fn store_edit(&mut self, edit: PhotoEdit) {
        if self.edits.len() >= MAX_EDITS {
            let focused = self.focused().map(|row| row.variant);
            let idle: Vec<VariantId> = self
                .edits
                .iter()
                .filter(|(id, edit)| Some(**id) != focused && !edit.is_settling())
                .map(|(id, _)| *id)
                .take(MAX_EDITS / 4)
                .collect();
            for id in idle {
                self.edits.remove(&id);
            }
        }
        self.edits.insert(edit.variant, edit);
    }

    pub fn decode_state(&self) -> DecodeState {
        let Some(row) = self.focused() else {
            return DecodeState::default();
        };
        match row.status {
            PhotoStatus::Missing => {
                DecodeState::Failed(format!("The file is missing: {}", row.path.display()))
            }
            PhotoStatus::Unsupported => DecodeState::Failed(
                self.photo
                    .as_ref()
                    .and_then(|photo| photo.status_detail.clone())
                    .unwrap_or_else(|| "This file isn't supported".to_owned()),
            ),
            PhotoStatus::Available => self.decode.get(&row.path).cloned().unwrap_or_default(),
        }
    }

    /// Photos worth decoding ahead of time, around the focus.
    pub fn decode_neighbours(&self) -> Vec<LibraryRow> {
        self.library
            .neighbours(DECODE_REACH)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Photos past the decoded neighbours worth unpacking now, favouring the direction of
    /// travel. They cost memory and a worker, but no GPU.
    pub fn warm_neighbours(&self, forwards: bool) -> Vec<LibraryRow> {
        let ahead = self.library.rows_away(forwards, DECODE_REACH + 1, WARM_AHEAD);
        let behind = self.library.rows_away(!forwards, DECODE_REACH + 1, WARM_BEHIND);
        ahead.into_iter().chain(behind).cloned().collect()
    }

    /// Photos whose previews should be ready before the user gets to them.
    pub fn preview_neighbours(&self) -> Vec<LibraryRow> {
        self.library
            .neighbours(PREVIEW_REACH)
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn is_section_open(&self, section: Section) -> bool {
        self.open_sections.contains(&section)
    }

    pub fn set_section_open(&mut self, section: Section, open: bool) {
        if open {
            self.open_sections.insert(section);
        } else {
            self.open_sections.remove(&section);
        }
    }

    /// Imports whatever was opened from outside the app: a folder, or a file and its folder.
    pub fn open_paths(&mut self, paths: &[PathBuf]) {
        let Some(first) = paths.first() else {
            return;
        };
        let (root, focus) = if first.is_dir() {
            (first.clone(), None)
        } else {
            let folder = first.parent().filter(|parent| !parent.as_os_str().is_empty());
            (
                folder.unwrap_or(Path::new(".")).to_path_buf(),
                Some(first.clone()),
            )
        };
        self.import.folder = root.display().to_string();
        self.import.focus = focus.clone();
        self.import.phase = ImportPhase::Running(None);
        self.effects.push(Effect::StartImport { root, focus });
    }

    /// Ends the frame: what changed becomes a history step unless a gesture is under way.
    pub fn end_frame(&mut self) {
        let focused = self.focused().map(|row| row.variant);
        let (busy, now) = (self.gesture_active, self.now);
        for (id, edit) in &mut self.edits {
            edit.settle(busy && Some(*id) == focused, now);
            self.writes.append(&mut edit.take_writes());
        }
    }

    /// Whether a change is waiting to see if more of it follows.
    pub fn is_settling(&self) -> bool {
        self.edits.values().any(PhotoEdit::is_settling)
    }

    /// Commits everything at once, for closing the window or losing the GPU.
    pub fn flush_edits(&mut self) {
        for edit in self.edits.values_mut() {
            edit.commit();
            self.writes.append(&mut edit.take_writes());
        }
    }

    /// The sidebar's counts are stale. Asking is coalesced, so a run of ratings costs one read.
    pub fn counts_changed(&mut self) {
        self.lists_wanted = true;
    }

    pub fn take_lists_request(&mut self) -> bool {
        let ask = self.lists_wanted && !self.lists_pending;
        if ask {
            self.lists_wanted = false;
            self.lists_pending = true;
        }
        ask
    }

    pub fn take_writes(&mut self) -> Vec<Write> {
        std::mem::take(&mut self.writes)
    }

    pub fn session(&self) -> Session {
        Session {
            variant: self.focused().map(|row| row.variant.0),
            develop: self.module == Module::Develop,
            folder: self
                .library
                .filter()
                .folder
                .map(|filter| (filter.folder.0, filter.include_subfolders)),
            collection: self.library.filter().collection.map(|id| id.0),
        }
    }

    pub fn restore_session(&mut self, session: &Session) {
        self.module = if session.develop {
            Module::Develop
        } else {
            Module::Library
        };
        let folder = session.folder.map(|(id, include_subfolders)| FolderFilter {
            folder: unlight_catalog::FolderId(id),
            include_subfolders,
        });
        let collection = session.collection.map(CollectionId);
        self.library.set_filter(Filter {
            folder,
            collection,
            ..Filter::default()
        });
        if let Some(variant) = session.variant {
            self.library.select_variant(VariantId(variant));
        }
    }

    pub fn apply(&mut self, action: Action) {
        match action {
            Action::ShowGrid => self.show_library(LibraryView::Grid),
            Action::ShowLoupe => self.show_library(LibraryView::Loupe),
            Action::ShowCompare => self.show_library(LibraryView::Compare),
            Action::ShowSurvey => self.show_library(LibraryView::Survey),
            Action::ShowDevelop => self.module = Module::Develop,
            Action::SetFlag(Flag::Reject) if self.tool == Tool::Crop => self.flip_crop(),
            Action::SetFlag(flag) => {
                self.set_flag(flag);
                self.advance_if_auto();
            }
            Action::SetRating(rating) => {
                self.set_rating(rating);
                self.advance_if_auto();
            }
            Action::RateAndAdvance(rating) => {
                self.set_rating(rating);
                self.step_photo(1);
            }
            Action::FlagAndAdvance(flag) => {
                self.set_flag(flag);
                self.step_photo(1);
            }
            Action::ToggleAutoAdvance => self.auto_advance = !self.auto_advance,
            Action::ToggleLabel(label) => self.toggle_label(label),
            Action::NextPhoto => self.step_photo(1),
            Action::PreviousPhoto => self.step_photo(-1),
            Action::PhotoAbove => self.step_rows(-1),
            Action::PhotoBelow => self.step_rows(1),
            Action::SelectAll => self.effects.push(Effect::SelectAll),
            Action::SelectNone => self.library.clear_selection(),
            Action::ToggleClipping => {
                self.clipping = !self.clipping;
                self.notify(if self.clipping {
                    "Clipping shown"
                } else {
                    "Clipping hidden"
                });
            }
            Action::ToggleTool(tool) => self.toggle_tool(tool),
            Action::ToggleCompare => self.toggle_compare(),
            Action::CompareSplit => self.set_compare(Compare::Split),
            Action::CompareSideBySide => self.set_compare(Compare::SideBySide),
            Action::ToggleZoom => self.view.toggle_at(self.view.center),
            Action::ZoomIn | Action::ZoomOut => {}
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::ToggleSidePanels => {
                let show = !(self.panels.left || self.panels.right);
                self.panels.left = show;
                self.panels.right = show;
            }
            Action::ToggleAllPanels => {
                let show = !(self.panels.left || self.panels.right || self.panels.filmstrip);
                self.panels = Panels {
                    left: show,
                    right: show,
                    filmstrip: show,
                    top: show,
                };
            }
            Action::ToggleFilmstrip => self.panels.filmstrip = !self.panels.filmstrip,
            Action::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                self.effects.push(Effect::SetFullscreen(self.fullscreen));
            }
            Action::CycleLights => {
                self.lights = match self.lights {
                    Lights::On => Lights::Dim,
                    Lights::Dim => Lights::Off,
                    Lights::Off => Lights::On,
                };
            }
            Action::CopySettings => self.dialog = Some(Dialog::CopySettings),
            Action::PasteSettings => self.paste_settings(),
            Action::ResetAll => self.reset_all(),
            Action::ToggleBlackAndWhite => self.toggle_black_and_white(),
            Action::AutoTone => self.effects.push(Effect::AutoTone),
            Action::ToggleSoftProof if self.module == Module::Library => self.toggle_stack_collapsed(),
            Action::ToggleSoftProof => self.toggle_soft_proof(),
            Action::ToggleGamutWarning => self.proof.gamut_warning = !self.proof.gamut_warning,
            Action::VirtualCopy => {
                if let Some(row) = self.focused() {
                    self.writes.push(Write::VirtualCopy(row.variant));
                }
            }
            Action::OpenImport => self.open_import(),
            Action::OpenExport => self.open_export(),
            Action::ExportWithPrevious => self.export_with_previous(),
            Action::ExportPreset(index) => self.export_with_preset(index),
            Action::PhotoMerge(kind) => self.open_merge(kind),
            Action::Denoise => self.open_denoise(),
            Action::Confirm => self.confirm(),
            Action::Cancel => self.cancel(),
            Action::ToggleAspectLock => self.toggle_aspect_lock(),
            Action::ToggleMaskOverlay => self.local.overlay = !self.local.overlay,
            Action::ToolSmaller => self.resize_tool(-1),
            Action::ToolLarger => self.resize_tool(1),
            Action::DeleteSelected => self.delete_selected(),
            Action::ShowShortcuts => self.dialog = Some(Dialog::Shortcuts),
            Action::Turn(turn) => self.turn_selection(turn),
            Action::ToggleQuickCollection => self.toggle_quick_collection(),
            Action::StackPhotos => self.stack_selection(),
            Action::UnstackPhotos => self.unstack_selection(),
            Action::ToggleStackCollapsed => self.toggle_stack_collapsed(),
            Action::SetStackCover => self.set_stack_cover(),
            Action::AutoStack => self.auto_stack(),
            Action::StackWithCopies => self.stack_with_copies(),
            Action::ShowInFileManager => self.show_selection_in_file_manager(),
        }
    }

    /// The open photo turns here so it answers at once. In the Library, the rest of the
    /// selection goes with it, which is the catalog's job. Develop only ever edits one photo.
    fn turn_selection(&mut self, turn: Orientation) {
        let focused = self.focused().map(|row| row.variant).filter(|id| self.edits.contains_key(id));
        let others: Vec<VariantId> = if self.module == Module::Develop && focused.is_some() {
            Vec::new()
        } else {
            self.library.selection().into_iter().filter(|id| Some(*id) != focused).collect()
        };
        if focused.is_some()
            && let Some(edit) = self.edit_mut()
        {
            edit.recipe.turn(turn);
            edit.note(turn_label(turn), "", Step::New);
        }
        if !others.is_empty() {
            self.writes.push(Write::TurnVariants { variants: others, turn });
        }
    }

    pub fn ask_to_remove_selection(&mut self) {
        let variants = self.library.selection();
        if !variants.is_empty() {
            self.dialog = Some(Dialog::RemovePhotos { variants });
        }
    }

    /// Unsaved edits go first, so nothing tries to save to a photo that has already left.
    pub fn remove_variants(&mut self, variants: Vec<VariantId>) {
        self.dialog = None;
        self.flush_edits();
        self.writes.push(Write::RemoveVariants(variants));
    }

    pub fn remove_folder(&mut self, folder: FolderId) {
        self.dialog = None;
        self.flush_edits();
        self.writes.push(Write::RemoveFolder(folder));
    }

    pub fn variants_removed(&mut self, variants: &[VariantId]) {
        self.edits.retain(|id, _| !variants.contains(id));
        self.library.forget(variants);
    }

    /// There's no telling which photos went without asking, but edits reload from the catalog.
    pub fn folder_removed(&mut self) {
        self.edits.clear();
        let filter = self.library.filter();
        let filtered = filter.folder.map(|filter| filter.folder);
        if filtered.is_some_and(|id| !self.lists.folders.iter().any(|folder| folder.id == id)) {
            self.library.set_filter(Filter { folder: None, ..filter.clone() });
        }
        self.library.forget(&[]);
    }

    fn show_library(&mut self, view: LibraryView) {
        self.module = Module::Library;
        self.library_view = view;
    }

    fn step_photo(&mut self, delta: isize) {
        self.leave_tool();
        self.library.step(delta);
    }

    /// Up and down move a whole row in the grid, and work like left and right elsewhere.
    fn step_rows(&mut self, rows: isize) {
        let in_grid = self.module == Module::Library && self.library_view == LibraryView::Grid;
        self.step_photo(if in_grid {
            rows * self.grid_columns.max(1) as isize
        } else {
            rows
        });
    }

    fn set_flag(&mut self, flag: Flag) {
        let ids = self.library.selection();
        if ids.is_empty() {
            return;
        }
        self.library.update_rows(&ids, |row| row.flag = flag);
        self.writes.push(Write::SetFlag(ids, flag));
        self.notify(match flag {
            Flag::Pick => "Flagged as Pick",
            Flag::Reject => "Flagged as Rejected",
            Flag::Unflagged => "Flag removed",
        });
    }

    fn set_rating(&mut self, rating: u8) {
        let ids = self.library.selection();
        if ids.is_empty() {
            return;
        }
        self.library.update_rows(&ids, |row| row.rating = rating);
        self.writes.push(Write::SetRating(ids, rating));
        self.notify(match rating {
            0 => "Rating removed".to_owned(),
            1 => "1 star".to_owned(),
            stars => format!("{stars} stars"),
        });
    }

    fn advance_if_auto(&mut self) {
        if self.auto_advance && self.library.selection_len() > 0 {
            self.step_photo(1);
        }
    }

    fn toggle_label(&mut self, label: Label) {
        let Some(current) = self.focused().map(|row| row.label) else {
            return;
        };
        let chosen = if current == label { Label::None } else { label };
        let ids = self.library.selection();
        self.library.update_rows(&ids, |row| row.label = chosen);
        self.writes.push(Write::SetLabel(ids, chosen));
        self.notify(format!("Label: {}", library::label_name(chosen)));
    }

    fn toggle_tool(&mut self, tool: Tool) {
        if self.tool == tool {
            self.leave_tool();
            return;
        }
        self.leave_tool();
        self.module = Module::Develop;
        self.tool = tool;
        if tool == Tool::Crop {
            self.view.zoom = Zoom::Fit;
            self.crop_on_entry = self.edit().map(|edit| edit.recipe.crop);
        }
        if tool == Tool::Guides {
            self.view.zoom = Zoom::Fit;
            if let Some(edit) = self.edit_mut()
                && edit.recipe.transform.upright != Upright::Guided
            {
                edit.recipe.transform.upright = Upright::Guided;
                edit.recipe.transform.upright_sideways = false;
                edit.note("Upright", "Guided", Step::New);
            }
        }
    }

    fn leave_tool(&mut self) {
        self.tool = Tool::None;
        self.crop_on_entry = None;
    }

    fn confirm(&mut self) {
        if self.dialog == Some(Dialog::CopySettings) {
            self.confirm_copy();
        } else if self.dialog.is_none() && matches!(self.tool, Tool::Crop | Tool::Guides) {
            self.leave_tool();
        }
    }

    fn cancel(&mut self) {
        if self.dialog.take().is_some() {
            return;
        }
        if self.step_back_in_masks() {
            return;
        }
        if self.tool == Tool::Crop
            && let Some(original) = self.crop_on_entry
            && let Some(edit) = self.edit_mut()
            && edit.recipe.crop != original
        {
            edit.recipe.crop = original;
            edit.note("Cancel Crop", "", Step::New);
        }
        if self.lights != Lights::On {
            self.lights = Lights::On;
        }
        self.leave_tool();
    }

    fn toggle_compare(&mut self) {
        if self.compare == Compare::Off {
            self.compare = self.last_compare;
        } else {
            self.last_compare = self.compare;
            self.compare = Compare::Off;
        }
    }

    fn set_compare(&mut self, compare: Compare) {
        self.compare = if self.compare == compare {
            Compare::Off
        } else {
            compare
        };
        if compare != Compare::Off {
            self.last_compare = compare;
        }
    }

    fn undo(&mut self) {
        let undone = self.edit_mut().and_then(PhotoEdit::undo);
        self.notify(undone.map_or("Nothing to undo".to_owned(), |label| format!("Undo: {label}")));
    }

    fn redo(&mut self) {
        let redone = self.edit_mut().and_then(PhotoEdit::redo);
        self.notify(redone.map_or("Nothing to redo".to_owned(), |label| format!("Redo: {label}")));
    }

    /// The Copy dialog's button: remembers the recipe and the ticked groups.
    pub fn confirm_copy(&mut self) {
        self.dialog = None;
        if let Some(edit) = self.edit() {
            let selection = self.copy_selection;
            let shown = self.shown_orientation(&edit.recipe);
            self.clipboard = Some(CopiedSettings::new(edit.recipe.clone(), selection).shown_as(shown));
            self.notify(format!("Copied {} setting groups", selection.count()));
        }
    }

    /// How the open photo is shown: the way the camera held it, then the user's turns.
    fn shown_orientation(&self, recipe: &Recipe) -> Orientation {
        let camera = self.photo.as_ref().map_or(Orientation::Normal, |photo| Orientation::from_libraw(photo.orientation));
        camera.then(recipe.orientation)
    }

    fn paste_settings(&mut self) {
        let Some(copied) = self.clipboard.clone() else {
            self.notify("Nothing copied yet");
            return;
        };
        let focused = self.focused().map(|row| row.variant);
        let others: Vec<VariantId> = self
            .library
            .selection()
            .into_iter()
            .filter(|id| Some(*id) != focused)
            .collect();
        let target_shown = self.edit().map(|edit| self.shown_orientation(&edit.recipe));
        if let Some(edit) = self.edit_mut() {
            match target_shown {
                Some(shown) => copied.paste_onto_shown_as(&mut edit.recipe, shown),
                None => copied.paste_onto(&mut edit.recipe),
            }
            edit.note("Paste Settings", "", Step::New);
        }
        let count = others.len() + 1;
        if !others.is_empty() {
            self.writes.push(Write::PasteSettings {
                variants: others,
                settings: Box::new(copied),
            });
        }
        let mut message = if count > 1 {
            format!("Settings pasted onto {count} photos")
        } else {
            "Settings pasted".to_owned()
        };
        let left_behind = left_behind(&self.clipboard);
        if left_behind > 0 {
            message.push_str(&format!(
                ". {} not copied: it only fits its own photo, so use Select Subject or Select Sky there",
                count_of(left_behind, "AI mask was", "AI masks were")
            ));
        }
        self.notify(message);
    }

    fn reset_all(&mut self) {
        if let Some(edit) = self.edit_mut() {
            edit.reset_all();
            self.notify("All settings reset");
        }
    }

    fn toggle_black_and_white(&mut self) {
        if let Some(edit) = self.edit_mut() {
            let enabled = !edit.recipe.black_and_white.enabled;
            edit.recipe.black_and_white.enabled = enabled;
            let name = if enabled { "Black & White" } else { "Color" };
            edit.note("Treatment", name, Step::New);
        }
    }

    fn toggle_soft_proof(&mut self) {
        self.proof.enabled = !self.proof.enabled;
        if self.proof.enabled && !self.proof.searched {
            self.proof.searched = true;
            self.effects.push(Effect::SearchProofProfiles);
        }
    }

    fn toggle_aspect_lock(&mut self) {
        if self.tool == Tool::Crop {
            self.crop_tool.lock = match self.crop_tool.lock {
                AspectLock::Free => AspectLock::Original,
                _ => AspectLock::Free,
            };
        }
    }

    fn flip_crop(&mut self) {
        self.crop_tool.portrait = !self.crop_tool.portrait;
    }

    /// The crop rectangle in display orientation, for a photo with this aspect.
    pub fn crop_rect(&self, orientation: Orientation) -> Option<CropRect> {
        self.edit()
            .map(|edit| CropRect::from_crop(&edit.recipe.crop, orientation))
    }

    /// Applies a newly chosen aspect ratio to the current crop.
    pub fn apply_aspect_lock(&mut self, orientation: Orientation, photo_aspect: f32) {
        let tool = self.crop_tool;
        let Some(ratio) = tool.lock.ratio(photo_aspect, tool.portrait) else {
            return;
        };
        if let Some(edit) = self.edit_mut() {
            let rect = CropRect::from_crop(&edit.recipe.crop, orientation);
            fit_ratio(&rect, ratio, photo_aspect).apply_to(&mut edit.recipe.crop, orientation);
            edit.note("Crop", tool.lock.label(), Step::New);
        }
    }

    /// Adds a guide for Guided Upright. Past the limit, the oldest makes way.
    pub fn add_guide(&mut self, guide: GuideLine) {
        if let Some(edit) = self.edit_mut() {
            let guides = &mut edit.recipe.transform.guides;
            if guides.len() >= MAX_GUIDES {
                guides.remove(0);
            }
            guides.push(guide);
            edit.note("Upright Guide", "", Step::New);
        }
    }

    pub fn remove_guide(&mut self, index: usize) {
        if let Some(edit) = self.edit_mut()
            && index < edit.recipe.transform.guides.len()
        {
            edit.recipe.transform.guides.remove(index);
            edit.note("Remove Guide", "", Step::New);
        }
    }

    fn open_import(&mut self) {
        if !self.import.is_running() {
            self.import.phase = ImportPhase::Choosing;
        }
        self.dialog = Some(Dialog::Import);
    }

    /// The selected photos' files, as the grid lists them.
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.library.selected_rows().into_iter().map(|row| row.path).collect()
    }

    /// Whether Photo Merge can start on what's selected.
    pub fn can_merge(&self) -> bool {
        self.merge_run.is_none() && merge::merge_problem(&self.selected_paths()).is_none()
    }

    fn open_merge(&mut self, kind: unlight_raw::MergeKind) {
        if self.merge_run.is_some() {
            self.dialog = Some(Dialog::PhotoMerge);
            return;
        }
        let sources = self.selected_paths();
        if let Some(problem) = merge::merge_problem(&sources) {
            self.notify(problem);
            return;
        }
        self.merge_form = Some(merge::MergeForm::new(kind, sources));
        self.dialog = Some(Dialog::PhotoMerge);
    }

    /// The photos AI Denoise would work on, with what is wrong with any it can't.
    pub fn denoise_sources(&self) -> (Vec<denoise::DenoiseSource>, Vec<String>) {
        let mut sources = Vec::new();
        let mut refused = Vec::new();
        for row in self.library.selected_rows() {
            let name = row
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            match denoise::denoise_problem(&row.path) {
                Some(problem) => refused.push(format!("{name} is {problem}")),
                None if sources
                    .iter()
                    .any(|source: &denoise::DenoiseSource| source.path == row.path) => {}
                None => sources.push(denoise::DenoiseSource {
                    variant: row.variant,
                    path: row.path.clone(),
                    size: [row.width, row.height],
                }),
            }
        }
        (sources, refused)
    }

    /// Whether Denoise can start on what's selected.
    pub fn can_denoise(&self) -> bool {
        cfg!(feature = "ai")
            && self.denoise_run.is_none()
            && !self.library.selected_rows().is_empty()
    }

    fn open_denoise(&mut self) {
        if !cfg!(feature = "ai") {
            self.notify("This build has no AI tools");
            return;
        }
        if self.denoise_run.is_some() {
            self.dialog = Some(Dialog::Denoise);
            return;
        }
        let (sources, refused) = self.denoise_sources();
        if sources.is_empty() {
            let reason = refused
                .first()
                .cloned()
                .unwrap_or_else(|| "Select a photo to denoise".to_owned());
            self.notify(reason);
            return;
        }
        if let Some(reason) = refused.first() {
            self.notify(format!("{reason}, so it was left out"));
        }
        self.denoise_form = Some(denoise::DenoiseForm::new(sources));
        self.dialog = Some(Dialog::Denoise);
    }

    fn open_export(&mut self) {
        if self.library.selection().is_empty() {
            self.notify("Select some photos to export");
            return;
        }
        self.export_form = Some(ExportForm::new(&self.export_prefs));
        self.dialog = Some(Dialog::Export);
    }

    /// Queues one run per pass over the selection, and remembers the settings of the first.
    fn queue_export(&mut self, passes: Vec<export::Pass>) {
        let variants = self.library.selection();
        if variants.is_empty() {
            self.notify("Select some photos to export");
            return;
        }
        if let Some((_, first)) = passes.first() {
            self.export_prefs.remember(first);
        }
        for (name, config) in passes {
            let label = format!("{name}, {}", transfer::count_of(variants.len(), "photo", "photos"));
            self.export.enqueue(label, variants.clone(), &config);
        }
        self.dialog = None;
        self.export_form = None;
    }

    /// Starts what the dialog is set up to do: its settings, and each preset ticked.
    pub fn start_export_from_form(&mut self) {
        let Some(form) = &self.export_form else {
            return;
        };
        let passes = form.passes();
        self.queue_export(passes);
    }

    fn export_with_previous(&mut self) {
        if self.library.selection().is_empty() {
            self.notify("Select some photos to export");
        } else if self.export_prefs.last.has_destination() {
            let config = self.export_prefs.last.clone();
            self.queue_export(vec![("Previous settings".to_owned(), config)]);
        } else {
            self.notify("Choose where to export first");
            self.open_export();
        }
    }

    fn export_with_preset(&mut self, index: usize) {
        let presets = self.export_prefs.presets();
        let Some(preset) = presets.get(index) else {
            return;
        };
        let mut config = preset.config.clone();
        if config.location.folder.is_empty() {
            config.location.folder.clone_from(&self.export_prefs.last.location.folder);
            config.location.place = self.export_prefs.last.location.place;
        }
        if config.has_destination() {
            self.queue_export(vec![(preset.name.clone(), config)]);
        } else {
            self.notify("Choose where to export first");
            self.open_export();
            if let Some(form) = &mut self.export_form {
                form.choose_preset(index);
            }
        }
    }

    pub fn last_export_config(&self) -> &ExportConfig {
        &self.export_prefs.last
    }

    /// Saves the ticked groups of the current edit as a preset.
    pub fn save_preset(&mut self, group: &str, name: &str) {
        let Some(recipe) = self.edit().map(|edit| edit.recipe.clone()) else {
            return;
        };
        let settings = partial_recipe(&recipe, &self.copy_selection);
        self.writes.push(Write::SavePreset {
            group: group.to_owned(),
            name: name.to_owned(),
            settings,
        });
        self.dialog = None;
    }

    /// Applies a preset, or just the ticked part of it.
    pub fn apply_preset(&mut self, preset: &Preset, only_selected: bool) {
        let settings = if only_selected {
            narrow_preset(&preset.settings, &self.copy_selection)
        } else {
            clipboard::portable_preset(&preset.settings)
        };
        let Some(edit) = self.edit_mut() else {
            return;
        };
        match settings.apply_to(&edit.recipe) {
            Ok(recipe) => {
                edit.recipe = recipe;
                edit.note(&format!("Preset: {}", preset.name), "", Step::New);
            }
            Err(error) => self.report_error(format!("Couldn't apply that preset: {error}")),
        }
    }

    pub fn preset_named(&self, id: PresetId) -> Option<&Preset> {
        self.lists.presets.iter().find(|preset| preset.id == id)
    }
}

fn left_behind(clipboard: &Option<CopiedSettings>) -> usize {
    clipboard
        .as_ref()
        .map_or(0, CopiedSettings::masks_left_behind)
}

#[cfg(test)]
mod tests {
    use super::{library::tests::loaded, *};
    use unlight_recipe::Recipe;

    fn state_with_photos(count: u64) -> AppState {
        let mut state = AppState {
            library: loaded(count),
            ..AppState::default()
        };
        for id in 0..count as i64 {
            state.store_edit(PhotoEdit::new(VariantId(id), Recipe::default()));
        }
        state
    }

    fn edit_field(state: &mut AppState, change: impl Fn(&mut Recipe)) {
        change(&mut state.edit_mut().expect("a photo").recipe);
    }

    #[test]
    fn turning_the_open_photo_hands_vertical_upright_the_other_axis() {
        let mut state = state_with_photos(1);
        edit_field(&mut state, |recipe| recipe.transform.upright = Upright::Vertical);
        state.apply(Action::Turn(Orientation::RotateCw));
        let transform = state.edit().expect("edit").recipe.transform.clone();
        assert!(transform.upright_sideways);
        state.apply(Action::Turn(Orientation::RotateCcw));
        assert!(!state.edit().expect("edit").recipe.transform.upright_sideways);
    }

    #[test]
    fn g_and_d_switch_modules() {
        let mut state = state_with_photos(1);
        state.apply(Action::ShowGrid);
        assert_eq!(state.module, Module::Library);
        state.apply(Action::ShowDevelop);
        assert_eq!(state.module, Module::Develop);
    }

    #[test]
    fn flags_ratings_and_labels_show_at_once_and_go_to_the_catalog() {
        let mut state = state_with_photos(2);
        state.apply(Action::SetFlag(Flag::Pick));
        state.apply(Action::SetRating(4));
        state.apply(Action::ToggleLabel(Label::Green));
        let row = state.library.row(0).expect("row");
        assert_eq!((row.flag, row.rating, row.label), (Flag::Pick, 4, Label::Green));
        assert_eq!(state.library.row(1).map(|row| row.rating), Some(0));
        let writes = state.take_writes();
        assert_eq!(writes[0], Write::SetFlag(vec![VariantId(0)], Flag::Pick));
        assert_eq!(writes[1], Write::SetRating(vec![VariantId(0)], 4));
        assert_eq!(writes[2], Write::SetLabel(vec![VariantId(0)], Label::Green));
    }

    #[test]
    fn a_rating_covers_the_whole_selection() {
        let mut state = state_with_photos(4);
        state.library.click(2, library::ClickKind::Extend);
        state.apply(Action::SetRating(5));
        assert_eq!(
            state.take_writes(),
            [Write::SetRating(
                vec![VariantId(0), VariantId(1), VariantId(2)],
                5
            )]
        );
        assert_eq!(state.library.row(2).map(|row| row.rating), Some(5));
    }

    #[test]
    fn pressing_a_label_twice_clears_it() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleLabel(Label::Red));
        state.apply(Action::ToggleLabel(Label::Red));
        assert_eq!(state.library.row(0).map(|row| row.label), Some(Label::None));
    }

    #[test]
    fn in_the_crop_tool_x_turns_the_crop_instead_of_rejecting() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleTool(Tool::Crop));
        state.apply(Action::SetFlag(Flag::Reject));
        assert!(state.crop_tool.portrait);
        assert_eq!(state.library.row(0).map(|row| row.flag), Some(Flag::Unflagged));
    }

    #[test]
    fn escape_undoes_the_crop_and_closes_the_tool() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleTool(Tool::Crop));
        edit_field(&mut state, |recipe| recipe.crop.left = 0.3);
        state.apply(Action::Cancel);
        assert_eq!(state.tool, Tool::None);
        assert_eq!(state.edit().map(|edit| edit.recipe.crop.left), Some(0.0));
    }

    #[test]
    fn enter_keeps_the_crop() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleTool(Tool::Crop));
        edit_field(&mut state, |recipe| recipe.crop.left = 0.3);
        state.apply(Action::Confirm);
        assert_eq!(state.tool, Tool::None);
        assert_eq!(state.edit().map(|edit| edit.recipe.crop.left), Some(0.3));
    }

    #[test]
    fn tab_hides_and_restores_the_side_panels() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleSidePanels);
        assert!(!state.panels.left && !state.panels.right && state.panels.filmstrip);
        state.apply(Action::ToggleSidePanels);
        assert!(state.panels.left && state.panels.right);
    }

    #[test]
    fn backslash_returns_to_the_last_compare_mode() {
        let mut state = state_with_photos(1);
        state.apply(Action::CompareSideBySide);
        assert_eq!(state.compare, Compare::SideBySide);
        state.apply(Action::ToggleCompare);
        assert_eq!(state.compare, Compare::Off);
        state.apply(Action::ToggleCompare);
        assert_eq!(state.compare, Compare::SideBySide);
    }

    #[test]
    fn fullscreen_is_requested_through_an_effect() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleFullscreen);
        assert_eq!(state.effects, [Effect::SetFullscreen(true)]);
    }

    #[test]
    fn copy_then_paste_moves_only_the_selection() {
        let mut state = state_with_photos(2);
        edit_field(&mut state, |recipe| {
            recipe.basic.exposure = 1.0;
            recipe.crop.left = 0.2;
        });
        state.apply(Action::CopySettings);
        assert_eq!(state.dialog, Some(Dialog::CopySettings));
        state.apply(Action::Confirm);
        assert_eq!(state.dialog, None);
        state.library.select(1);
        state.apply(Action::PasteSettings);
        state.end_frame();
        let pasted = state.edit().expect("edit");
        assert_eq!(pasted.recipe.basic.exposure, 1.0);
        assert_eq!(pasted.recipe.crop.left, 0.0);
        assert_eq!(pasted.history().entries().len(), 2);
    }

    #[test]
    fn pasting_onto_a_selection_sends_the_rest_to_the_catalog() {
        let mut state = state_with_photos(3);
        edit_field(&mut state, |recipe| recipe.basic.exposure = 1.0);
        state.apply(Action::CopySettings);
        state.apply(Action::Confirm);
        state.library.click(2, library::ClickKind::Extend);
        state.apply(Action::PasteSettings);
        let others = state.take_writes().into_iter().find_map(|write| match write {
            Write::PasteSettings { variants, .. } => Some(variants),
            _ => None,
        });
        assert_eq!(others, Some(vec![VariantId(0), VariantId(1)]));
    }

    #[test]
    fn status_messages_expire() {
        let mut state = AppState::default();
        state.notify("hello");
        assert!(state.status().is_some());
        state.now = 100.0;
        assert!(state.status().is_none());
    }

    #[test]
    fn stepping_leaves_the_crop_tool() {
        let mut state = state_with_photos(2);
        state.apply(Action::ToggleTool(Tool::Crop));
        state.apply(Action::NextPhoto);
        assert_eq!(state.tool, Tool::None);
        assert_eq!(state.library.focus(), Some(1));
    }

    #[test]
    fn up_and_down_move_a_grid_row() {
        let mut state = state_with_photos(30);
        state.module = Module::Library;
        state.grid_columns = 5;
        state.apply(Action::PhotoBelow);
        assert_eq!(state.library.focus(), Some(5));
        state.apply(Action::PhotoAbove);
        assert_eq!(state.library.focus(), Some(0));
    }

    #[test]
    fn choosing_an_aspect_crops_the_photo_to_it() {
        let mut state = state_with_photos(1);
        state.crop_tool.lock = AspectLock::Ratio(1, 1);
        state.apply_aspect_lock(Orientation::Normal, 1.5);
        let crop = state.edit().map(|edit| edit.recipe.crop).unwrap_or_default();
        assert!(((crop.right - crop.left) * 1.5 / (crop.bottom - crop.top) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn opening_a_file_imports_its_folder_and_remembers_the_file() {
        let mut state = AppState::default();
        state.open_paths(&["/photos/a.arw".into()]);
        assert_eq!(
            state.effects,
            [Effect::StartImport {
                root: "/photos".into(),
                focus: Some("/photos/a.arw".into())
            }]
        );
    }

    #[test]
    fn nothing_opened_means_nothing_imported() {
        let mut state = AppState::default();
        state.open_paths(&[]);
        assert!(state.effects.is_empty());
    }

    #[test]
    fn a_missing_file_says_where_it_was() {
        let mut state = state_with_photos(1);
        state
            .library
            .update_rows(&[VariantId(0)], |row| row.status = PhotoStatus::Missing);
        let DecodeState::Failed(message) = state.decode_state() else {
            panic!("expected a failure");
        };
        assert!(message.contains("/p/0.arw"), "{message}");
    }

    #[test]
    fn export_needs_something_selected() {
        let mut state = AppState::default();
        state.apply(Action::OpenExport);
        assert_eq!(state.dialog, None);
        let mut state = state_with_photos(1);
        state.apply(Action::OpenExport);
        assert_eq!(state.dialog, Some(Dialog::Export));
    }

    #[test]
    fn export_with_previous_goes_straight_to_the_queue_once_a_folder_is_known() {
        let mut state = state_with_photos(1);
        state.apply(Action::ExportWithPrevious);
        assert_eq!(state.dialog, Some(Dialog::Export), "no folder yet, so it asks");
        state.dialog = None;
        state.export_prefs.last.location.folder = "/out".into();
        state.apply(Action::ExportWithPrevious);
        assert_eq!(state.dialog, None);
        assert_eq!(state.export.requests.len(), 1);
        assert_eq!(state.export.requests[0].variants.len(), state.library.selection().len());
        assert_eq!(state.export.runs[0].total, state.library.selection().len());
    }

    #[test]
    fn a_preset_export_borrows_the_last_folder_and_queues_one_run() {
        let mut state = state_with_photos(1);
        state.export_prefs.last.location.folder = "/out".into();
        state.apply(Action::ExportPreset(1));
        assert_eq!(state.export.requests.len(), 1);
        assert_eq!(state.export.requests[0].plan.location.folder, "/out");
        assert!(state.export.runs[0].label.starts_with("Web JPEG"));
        assert_eq!(state.export_prefs.last.location.folder, "/out");
    }

    #[test]
    fn the_dialog_queues_the_current_settings_and_every_ticked_preset() {
        let mut state = state_with_photos(1);
        state.export_prefs.last.location.folder = "/out".into();
        state.apply(Action::OpenExport);
        let form = state.export_form.as_mut().unwrap();
        form.ticked.extend([1, 3]);
        state.start_export_from_form();
        assert_eq!(state.export.requests.len(), 3);
        assert_eq!(state.dialog, None);
        assert!(state.export_prefs.dirty || state.export_prefs.last.location.folder == "/out");
    }

    #[test]
    fn guides_stop_at_the_limit() {
        let mut state = state_with_photos(1);
        for index in 0..=MAX_GUIDES {
            let start = [index as f32 * 0.1, 0.0];
            state.add_guide(GuideLine {
                start,
                end: [0.5, 1.0],
            });
        }
        let guides = &state.edit().expect("edit").recipe.transform.guides;
        assert_eq!(guides.len(), MAX_GUIDES);
        assert_eq!(guides[0].start[0], 0.1);
    }

    #[test]
    fn the_guides_tool_turns_upright_on() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleTool(Tool::Guides));
        assert_eq!(
            state.edit().map(|edit| edit.recipe.transform.upright),
            Some(Upright::Guided)
        );
    }

    #[test]
    fn soft_proofing_changes_nothing_about_the_photo() {
        let mut state = state_with_photos(1);
        let before = state.edit().expect("edit").clone();
        state.apply(Action::ToggleSoftProof);
        state.apply(Action::ToggleGamutWarning);
        state.end_frame();
        assert!(state.proof.enabled);
        assert_eq!(state.edit(), Some(&before));
        assert!(state.take_writes().is_empty());
    }

    #[test]
    fn the_first_proof_looks_for_profiles_once() {
        let mut state = state_with_photos(1);
        state.apply(Action::ToggleSoftProof);
        state.apply(Action::ToggleSoftProof);
        state.apply(Action::ToggleSoftProof);
        assert_eq!(state.effects, [Effect::SearchProofProfiles]);
    }

    #[test]
    fn auto_goes_through_an_effect_because_it_needs_the_photo() {
        let mut state = state_with_photos(1);
        state.apply(Action::AutoTone);
        assert_eq!(state.effects, [Effect::AutoTone]);
    }

    #[test]
    fn a_preset_changes_only_what_it_names() {
        let mut state = state_with_photos(1);
        edit_field(&mut state, |recipe| recipe.basic.contrast = 10.0);
        state.copy_selection.set_all(false);
        state.copy_selection.set(clipboard::SettingGroup::Presence, true);
        let mut source = Recipe::default();
        source.basic.vibrance = 25.0;
        let settings = partial_recipe(&source, &state.copy_selection);
        let preset = Preset {
            id: PresetId(1),
            group: "Mine".into(),
            name: "Pop".into(),
            settings,
        };
        state.apply_preset(&preset, false);
        state.end_frame();
        let edit = state.edit().expect("edit");
        assert_eq!(
            (edit.recipe.basic.contrast, edit.recipe.basic.vibrance),
            (10.0, 25.0)
        );
        assert_eq!(edit.history().current_label(), "Preset: Pop");
    }

    #[test]
    fn the_session_comes_back() {
        let state = state_with_photos(3);
        let session = state.session();
        let mut fresh = AppState {
            library: loaded(3),
            ..AppState::default()
        };
        fresh.restore_session(&session);
        assert_eq!(fresh.library.selection(), [VariantId(0)]);
    }
}
