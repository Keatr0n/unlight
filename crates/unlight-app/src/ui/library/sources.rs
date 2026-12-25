//! The left side of the Library: where photos come from. The Catalog section holds the
//! built-in views, then folders, collections and keywords each narrow the view. Photos
//! dragged from the grid drop onto collections and keywords.

use crate::{
    action::{Action, tip},
    state::{
        AppState, Dialog, Effect,
        organise::{CatalogView, RenameTarget, SourcesState},
        rules::SmartEditor,
        write::Write,
    },
    ui::{
        dnd::{self, Hit},
        left_panel::collapsible,
        library::tree::{TreeRow, tree_row},
        theme,
        widgets::{
            controls::{icon_button, note},
            icons::Icon,
        },
    },
};
use eframe::egui::{Frame, Id, Panel, Popup, Response, ScrollArea, TextEdit, Ui, vec2};
use std::collections::{HashMap, HashSet};
use unlight_catalog::{
    Collection, CollectionId, Filter, Folder, FolderFilter, FolderId, Keyword, KeywordId,
};

/// Nodes of a tree in display order, with how deep each sits. A branch that's folded keeps
/// its row but hides everything below.
fn flatten<T: Copy + Eq + std::hash::Hash>(
    roots: &[T],
    children: &HashMap<T, Vec<T>>,
    folded: &HashSet<T>,
) -> Vec<(T, usize)> {
    let mut out = Vec::new();
    let mut stack: Vec<(T, usize)> = roots.iter().rev().map(|id| (*id, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        out.push((id, depth));
        if folded.contains(&id) {
            continue;
        }
        if let Some(kids) = children.get(&id) {
            stack.extend(kids.iter().rev().map(|kid| (*kid, depth + 1)));
        }
    }
    out
}

fn folder_name(folder: &Folder) -> String {
    folder
        .path
        .file_name()
        .map_or_else(|| folder.path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

struct FolderTree {
    rows: Vec<(usize, usize)>,
    has_children: HashSet<FolderId>,
    totals: HashMap<FolderId, u64>,
}

fn folder_tree(folders: &[Folder], folded: &HashSet<FolderId>) -> FolderTree {
    let known: HashSet<FolderId> = folders.iter().map(|folder| folder.id).collect();
    let mut order: Vec<usize> = (0..folders.len()).collect();
    order.sort_by_key(|index| folder_name(&folders[*index]).to_lowercase());
    let mut children: HashMap<FolderId, Vec<FolderId>> = HashMap::new();
    let mut roots = Vec::new();
    for index in order {
        let folder = &folders[index];
        match folder.parent.filter(|parent| known.contains(parent)) {
            Some(parent) => children.entry(parent).or_default().push(folder.id),
            None => roots.push(folder.id),
        }
    }
    let position: HashMap<FolderId, usize> =
        folders.iter().enumerate().map(|(index, folder)| (folder.id, index)).collect();
    let mut totals: HashMap<FolderId, u64> = folders.iter().map(|folder| (folder.id, folder.photo_count)).collect();
    for folder in folders {
        let mut parent = folder.parent;
        while let Some(id) = parent.filter(|id| known.contains(id)) {
            *totals.entry(id).or_default() += folder.photo_count;
            parent = folders[position[&id]].parent;
        }
    }
    let rows = flatten(&roots, &children, folded)
        .into_iter()
        .map(|(id, depth)| (position[&id], depth))
        .collect();
    FolderTree { rows, has_children: children.keys().copied().collect(), totals }
}

fn catalog_section(ui: &mut Ui, state: &mut AppState) {
    let quick = state.quick_collection();
    let counts = state.lists.catalog_counts.clone();
    for view in CatalogView::ALL {
        let count = match view {
            CatalogView::All => counts.all,
            CatalogView::Quick => counts.quick,
            CatalogView::LastImport => counts.last_import,
            CatalogView::RecentlyEdited => counts.recently_edited,
            CatalogView::Unflagged => counts.unflagged,
            CatalogView::NoKeywords => counts.no_keywords,
            CatalogView::Missing => counts.missing,
        };
        let active = view.is_active(state.library.filter(), quick);
        let dim = count == 0 && view != CatalogView::All && view != CatalogView::Quick;
        let row = tree_row(ui, &TreeRow::new(view.name()).count(Some(count)).selected(active).dim(dim));
        if row.response.clicked() {
            state.show_catalog_view(view);
        }
        if view == CatalogView::Quick {
            quick_row_menu(&row.response, state);
            if let Hit::Released(variants) = dnd::photo_target(ui, &row.response) {
                state.writes.push(Write::AddToQuick(variants));
            }
        }
    }
}

fn quick_row_menu(response: &Response, state: &mut AppState) {
    response.context_menu(|ui| {
        if ui.button("Clear Quick Collection").clicked() {
            if let Some(quick) = state.quick_collection() {
                state.writes.push(Write::EmptyCollection(quick));
            }
            ui.close();
        }
        let is_target = state.lists.target_collection.is_none();
        if ui.add_enabled(!is_target, eframe::egui::Button::new("Make It the B Target")).clicked() {
            state.writes.push(Write::SetTargetCollection(None));
            ui.close();
        }
    });
}

#[derive(Default)]
struct FolderClicks {
    open: Option<FolderId>,
    toggle: Option<FolderId>,
    rescan: Option<usize>,
    remove: Option<usize>,
    reveal: Option<usize>,
}

fn folders_section(ui: &mut Ui, state: &mut AppState) {
    let tree = folder_tree(&state.lists.folders, &state.sources.folded_folders);
    let selected = state.library.filter().folder.map(|filter| filter.folder);
    let mut clicks = FolderClicks::default();
    for (index, depth) in &tree.rows {
        let folder = &state.lists.folders[*index];
        ui.push_id(folder.id.0, |ui| {
            let open = tree.has_children.contains(&folder.id).then(|| !state.sources.folded_folders.contains(&folder.id));
            let name = folder_name(folder);
            let count = tree.totals.get(&folder.id).copied();
            let row = TreeRow::new(&name).count(count).depth(*depth).open(open).selected(selected == Some(folder.id));
            let result = tree_row(ui, &row);
            if result.toggled {
                clicks.toggle = Some(folder.id);
            } else if result.response.clicked() {
                clicks.open = Some(folder.id);
            }
            result.response.on_hover_text(folder.path.display().to_string()).context_menu(|ui| {
                if ui.button("Show in File Manager").clicked() {
                    clicks.reveal = Some(*index);
                    ui.close();
                }
                if ui.button("Rescan").clicked() {
                    clicks.rescan = Some(*index);
                    ui.close();
                }
                if ui.button("Remove from Catalog…").clicked() {
                    clicks.remove = Some(*index);
                    ui.close();
                }
            });
        });
    }
    if state.lists.folders.is_empty() {
        note(ui, "Imported folders appear here.");
    }
    ui.add_space(theme::GRID);
    if icon_button(ui, Icon::Plus, &tip("Import a folder", Action::OpenImport), false).clicked() {
        state.apply(Action::OpenImport);
    }
    apply_folder_clicks(state, clicks);
}

fn apply_folder_clicks(state: &mut AppState, clicks: FolderClicks) {
    if let Some(folder) = clicks.toggle {
        SourcesState::toggle(&mut state.sources.folded_folders, folder);
    }
    if let Some(folder) = clicks.open {
        let chosen = FolderFilter { folder, include_subfolders: true };
        let base = state.library.filter().clone();
        let filter = CatalogView::All.filter(&base, None);
        state.library.set_filter(Filter { folder: Some(chosen), ..filter });
    }
    if let Some(folder) = clicks.remove.and_then(|index| state.lists.folders.get(index)) {
        let name = folder.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        state.dialog = Some(Dialog::RemoveFolder { folder: folder.id, name });
    }
    if let Some(path) = clicks.reveal.and_then(|index| state.lists.folders.get(index)).map(|folder| folder.path.clone()) {
        state.effects.push(Effect::ShowInFileManager(path));
    }
    if let Some(root) = clicks.rescan.and_then(|index| state.lists.folders.get(index)).map(|folder| folder.path.clone()) {
        state.import.phase = crate::state::transfer::ImportPhase::Running(None);
        state.effects.push(Effect::StartImport { root, focus: None });
    }
}

#[derive(Default)]
struct CollectionClicks {
    open: Option<CollectionId>,
    toggle: Option<CollectionId>,
    add_selection: Option<CollectionId>,
    remove_selection: Option<CollectionId>,
    delete: Option<CollectionId>,
    edit: Option<Collection>,
    rename: Option<Collection>,
    duplicate: Option<CollectionId>,
    target: Option<CollectionId>,
    new_in: Option<(CollectionId, bool)>,
    to_top: Option<CollectionId>,
    moved: Option<(CollectionId, Option<CollectionId>)>,
    dropped: Option<(CollectionId, Vec<unlight_catalog::VariantId>)>,
}

fn collection_menu(ui: &mut Ui, collection: &Collection, is_target: bool, clicks: &mut CollectionClicks) {
    let item = |ui: &mut Ui, label: &str| {
        let clicked = ui.button(label).clicked();
        if clicked {
            ui.close();
        }
        clicked
    };
    if collection.is_set {
        if item(ui, "New Collection in Set…") {
            clicks.new_in = Some((collection.id, false));
        }
        if item(ui, "New Set in Set…") {
            clicks.new_in = Some((collection.id, true));
        }
    } else if collection.rules.is_some() {
        if item(ui, "Edit Rules…") {
            clicks.edit = Some(collection.clone());
        }
    } else {
        if item(ui, "Add Selection") {
            clicks.add_selection = Some(collection.id);
        }
        if item(ui, "Remove Selection") {
            clicks.remove_selection = Some(collection.id);
        }
        let label = if is_target { "Target Collection (B)" } else { "Make It the B Target" };
        if ui.add_enabled(!is_target, eframe::egui::Button::new(label)).clicked() {
            clicks.target = Some(collection.id);
            ui.close();
        }
    }
    ui.separator();
    if item(ui, "Rename") {
        clicks.rename = Some(collection.clone());
    }
    if !collection.is_set && item(ui, "Duplicate") {
        clicks.duplicate = Some(collection.id);
    }
    if collection.parent.is_some() && item(ui, "Move to Top Level") {
        clicks.to_top = Some(collection.id);
    }
    if item(ui, "Delete") {
        clicks.delete = Some(collection.id);
    }
}

fn rename_field(ui: &mut Ui, state: &mut AppState) {
    let Some(renaming) = state.sources.renaming.as_mut() else {
        return;
    };
    let id = Id::unique("source rename");
    let field = TextEdit::singleline(&mut renaming.text).id(id).desired_width(ui.available_width() - 12.0);
    let response = ui.add(field);
    if !response.has_focus() && !response.lost_focus() {
        response.request_focus();
    }
    let escaped = ui.input(|input| input.key_pressed(eframe::egui::Key::Escape));
    if escaped {
        state.sources.renaming = None;
    } else if response.lost_focus() {
        state.finish_rename();
    }
}

fn collection_rows(ui: &mut Ui, state: &mut AppState, clicks: &mut CollectionClicks) {
    let selected = state.library.filter().collection;
    let list: Vec<Collection> = state.lists.collections.iter().filter(|each| !each.quick).cloned().collect();
    let known: HashSet<CollectionId> = list.iter().map(|each| each.id).collect();
    let mut children: HashMap<CollectionId, Vec<CollectionId>> = HashMap::new();
    let mut roots = Vec::new();
    for collection in &list {
        match collection.parent.filter(|parent| known.contains(parent)) {
            Some(parent) => children.entry(parent).or_default().push(collection.id),
            None => roots.push(collection.id),
        }
    }
    let by_id: HashMap<CollectionId, &Collection> = list.iter().map(|each| (each.id, each)).collect();
    let target = state.lists.target_collection;
    for (id, depth) in flatten(&roots, &children, &state.sources.folded_sets) {
        let collection = by_id[&id];
        ui.push_id(id.0, |ui| {
            let renaming = state.sources.renaming.as_ref().is_some_and(|each| each.target == RenameTarget::Collection(id));
            if renaming {
                rename_field(ui, state);
                return;
            }
            let open = collection.is_set.then(|| !state.sources.folded_sets.contains(&id));
            let count = (!collection.is_set).then(|| state.lists.collection_counts.get(&id).copied().unwrap_or(0));
            let label = if target == Some(id) { format!("{}  (B)", collection.name) } else { collection.name.clone() };
            let row = TreeRow::new(&label).count(count).depth(depth).open(open).selected(selected == Some(id)).draggable();
            let result = tree_row(ui, &row);
            collection_row_events(ui, &result.response, collection, result.toggled, clicks);
            result.response.context_menu(|ui| collection_menu(ui, collection, target == Some(id), clicks));
        });
    }
    if list.is_empty() {
        note(ui, "Group photos by hand, or by rules that keep themselves up to date.");
    }
}

fn collection_row_events(ui: &Ui, response: &Response, collection: &Collection, toggled: bool, clicks: &mut CollectionClicks) {
    if toggled {
        clicks.toggle = Some(collection.id);
    } else if response.clicked() && !collection.is_set {
        clicks.open = Some(collection.id);
    } else if response.clicked() {
        clicks.toggle = Some(collection.id);
    }
    if response.drag_started() {
        response.dnd_set_drag_payload(dnd::CollectionMove(collection.id));
    }
    if collection.is_set {
        match dnd::collection_target(ui, response) {
            Hit::Released(moving) if moving != collection.id => clicks.moved = Some((moving, Some(collection.id))),
            _ => {}
        }
    }
    if !collection.is_set
        && collection.rules.is_none()
        && let Hit::Released(variants) = dnd::photo_target(ui, response)
    {
        clicks.dropped = Some((collection.id, variants));
    }
}

fn collections_section(ui: &mut Ui, state: &mut AppState) {
    let mut clicks = CollectionClicks::default();
    collection_rows(ui, state, &mut clicks);
    if dnd::collection_in_flight(ui.ctx()) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW_HEIGHT), eframe::egui::Sense::hover());
        ui.painter().text(rect.left_center() + vec2(6.0, 0.0), eframe::egui::Align2::LEFT_CENTER, "Top level", theme::small(), theme::TEXT_FAINT);
        if let Hit::Released(moving) = dnd::collection_target(ui, &response) {
            clicks.moved = Some((moving, None));
        }
    }
    ui.add_space(theme::GRID);
    let plus = icon_button(ui, Icon::Plus, "New collection, set or smart collection", false);
    Popup::menu(&plus).show(|ui| {
        if ui.button("New Collection from Selection…").clicked() {
            state.dialog = Some(Dialog::NewCollection { name: String::new() });
            ui.close();
        }
        if ui.button("New Collection Set…").clicked() {
            state.dialog = Some(Dialog::NewSet { name: String::new(), parent: None });
            ui.close();
        }
        if ui.button("New Smart Collection…").clicked() {
            state.smart_editor = Some(SmartEditor::default());
            state.dialog = Some(Dialog::SmartCollection);
            ui.close();
        }
    });
    apply_collection_clicks(state, clicks);
}

fn apply_collection_clicks(state: &mut AppState, clicks: CollectionClicks) {
    let variants = state.library.selection();
    if let Some(collection) = clicks.toggle {
        SourcesState::toggle(&mut state.sources.folded_sets, collection);
    }
    if let Some(collection) = clicks.open {
        let base = state.library.filter().clone();
        let filter = CatalogView::All.filter(&base, None);
        state.library.set_filter(Filter { collection: Some(collection), ..filter });
    }
    if let Some(collection) = clicks.add_selection {
        state.drop_on_collection(collection, variants.clone());
    }
    if let Some(collection) = clicks.remove_selection {
        state.writes.push(Write::RemoveFromCollection { collection, variants });
    }
    if let Some((collection, variants)) = clicks.dropped {
        state.drop_on_collection(collection, variants);
    }
    if let Some(id) = clicks.delete {
        state.writes.push(Write::DeleteCollection(id));
        if state.library.filter().collection == Some(id) {
            state.library.set_filter(Filter::default());
        }
    }
    if let Some(collection) = clicks.edit
        && let Some(rules) = &collection.rules
    {
        state.smart_editor = Some(SmartEditor::editing(collection.id, &collection.name, rules));
        state.dialog = Some(Dialog::SmartCollection);
    }
    if let Some(collection) = clicks.rename {
        state.begin_rename(RenameTarget::Collection(collection.id), collection.name);
    }
    if let Some(id) = clicks.duplicate {
        state.writes.push(Write::DuplicateCollection(id));
    }
    if let Some(id) = clicks.target {
        state.writes.push(Write::SetTargetCollection(Some(id)));
    }
    if let Some(id) = clicks.to_top {
        state.writes.push(Write::MoveCollection { collection: id, parent: None });
    }
    if let Some((collection, parent)) = clicks.moved {
        state.writes.push(Write::MoveCollection { collection, parent });
    }
    if let Some((parent, is_set)) = clicks.new_in {
        state.dialog = Some(if is_set {
            Dialog::NewSet { name: String::new(), parent: Some(parent) }
        } else {
            Dialog::NewCollection { name: String::new() }
        });
    }
}

#[derive(Default)]
struct KeywordClicks {
    open: Option<KeywordId>,
    toggle: Option<KeywordId>,
    rename: Option<Keyword>,
    delete: Option<KeywordId>,
    merge: Option<(KeywordId, KeywordId)>,
    dropped: Option<(KeywordId, Vec<unlight_catalog::VariantId>)>,
}

fn keyword_menu(ui: &mut Ui, keyword: &Keyword, others: &[&Keyword], has_children: bool, clicks: &mut KeywordClicks) {
    if ui.button("Rename").clicked() {
        clicks.rename = Some(keyword.clone());
        ui.close();
    }
    ui.add_enabled_ui(!has_children, |ui| {
        ui.menu_button("Merge Into", |ui| {
            for other in others.iter().filter(|other| other.id != keyword.id).take(40) {
                if ui.button(&other.name).clicked() {
                    clicks.merge = Some((keyword.id, other.id));
                    ui.close();
                }
            }
        });
    });
    if ui.button("Delete").clicked() {
        clicks.delete = Some(keyword.id);
        ui.close();
    }
}

fn keywords_section(ui: &mut Ui, state: &mut AppState) {
    let keywords = state.lists.keywords.clone();
    let known: HashSet<KeywordId> = keywords.iter().map(|each| each.id).collect();
    let mut children: HashMap<KeywordId, Vec<KeywordId>> = HashMap::new();
    let mut roots = Vec::new();
    for keyword in &keywords {
        match keyword.parent.filter(|parent| known.contains(parent)) {
            Some(parent) => children.entry(parent).or_default().push(keyword.id),
            None => roots.push(keyword.id),
        }
    }
    roots.sort_by_key(|id| keywords.iter().find(|each| each.id == *id).map(|each| each.name.to_lowercase()));
    let by_id: HashMap<KeywordId, &Keyword> = keywords.iter().map(|each| (each.id, each)).collect();
    let all: Vec<&Keyword> = keywords.iter().collect();
    let selected = state.library.filter().keyword;
    let mut clicks = KeywordClicks::default();
    for (id, depth) in flatten(&roots, &children, &state.sources.folded_keywords) {
        let keyword = by_id[&id];
        ui.push_id(("keyword", id.0), |ui| {
            let renaming = state.sources.renaming.as_ref().is_some_and(|each| each.target == RenameTarget::Keyword(id));
            if renaming {
                rename_field(ui, state);
                return;
            }
            let has_children = children.contains_key(&id);
            let open = has_children.then(|| !state.sources.folded_keywords.contains(&id));
            let count = state.lists.keyword_counts.get(&id).copied();
            let row = TreeRow::new(&keyword.name).count(count).depth(depth).open(open).selected(selected == Some(id));
            let result = tree_row(ui, &row);
            if result.toggled {
                clicks.toggle = Some(id);
            } else if result.response.clicked() {
                clicks.open = Some(id);
            }
            if let Hit::Released(variants) = dnd::photo_target(ui, &result.response) {
                clicks.dropped = Some((id, variants));
            }
            result.response.context_menu(|ui| keyword_menu(ui, keyword, &all, has_children, &mut clicks));
        });
    }
    if keywords.is_empty() {
        note(ui, "Keywords you add to photos are listed here. Drag photos onto one to tag them.");
    }
    apply_keyword_clicks(state, clicks);
}

fn apply_keyword_clicks(state: &mut AppState, clicks: KeywordClicks) {
    if let Some(keyword) = clicks.toggle {
        SourcesState::toggle(&mut state.sources.folded_keywords, keyword);
    }
    if let Some(keyword) = clicks.open {
        let filter = state.library.filter().clone();
        let keyword = (filter.keyword != Some(keyword)).then_some(keyword);
        state.library.set_filter(Filter { keyword, ..filter });
    }
    if let Some((keyword, variants)) = clicks.dropped {
        state.drop_on_keyword(keyword, variants);
    }
    if let Some(keyword) = clicks.rename {
        state.begin_rename(RenameTarget::Keyword(keyword.id), keyword.name);
    }
    if let Some(keyword) = clicks.delete {
        state.writes.push(Write::DeleteKeyword(keyword));
        if state.library.filter().keyword == Some(keyword) {
            let filter = state.library.filter().clone();
            state.library.set_filter(Filter { keyword: None, ..filter });
        }
    }
    if let Some((from, into)) = clicks.merge {
        state.writes.push(Write::MergeKeyword { from, into });
    }
}

pub fn show(ui: &mut Ui, state: &mut AppState) {
    let panel = Panel::left("library sources")
        .exact_size(theme::LEFT_PANEL_WIDTH)
        .show_separator_line(false)
        .frame(Frame::new().fill(theme::PANEL));
    let mut open = state.panels.left;
    panel.show_collapsible(ui, &mut open, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ScrollArea::vertical().id_salt("sources scroll").auto_shrink([false, false]).show(ui, |ui| {
            collapsible(ui, "Catalog", true, |ui| catalog_section(ui, state));
            collapsible(ui, "Folders", true, |ui| folders_section(ui, state));
            collapsible(ui, "Collections", true, |ui| collections_section(ui, state));
            collapsible(ui, "Keywords", true, |ui| keywords_section(ui, state));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: i64, parent: Option<i64>, path: &str, count: u64) -> Folder {
        Folder { id: FolderId(id), parent: parent.map(FolderId), path: path.into(), photo_count: count }
    }

    #[test]
    fn folders_nest_by_parent_and_roll_up_their_counts() {
        let folders = [
            folder(1, None, "/photos", 1),
            folder(2, Some(1), "/photos/2024", 2),
            folder(3, Some(2), "/photos/2024/may", 4),
            folder(4, Some(1), "/photos/2023", 8),
        ];
        let tree = folder_tree(&folders, &HashSet::new());
        let names: Vec<(String, usize)> =
            tree.rows.iter().map(|(index, depth)| (folder_name(&folders[*index]), *depth)).collect();
        assert_eq!(
            names,
            [("photos".into(), 0), ("2023".into(), 1), ("2024".into(), 1), ("may".into(), 2)]
        );
        assert_eq!(tree.totals[&FolderId(1)], 15);
        assert_eq!(tree.totals[&FolderId(2)], 6);
        assert!(tree.has_children.contains(&FolderId(2)) && !tree.has_children.contains(&FolderId(3)));
    }

    #[test]
    fn a_folded_folder_hides_what_is_inside_it() {
        let folders = [folder(1, None, "/a", 0), folder(2, Some(1), "/a/b", 0), folder(3, Some(2), "/a/b/c", 0)];
        let folded: HashSet<FolderId> = [FolderId(2)].into();
        let tree = folder_tree(&folders, &folded);
        assert_eq!(tree.rows.len(), 2);
    }

    #[test]
    fn a_dash_in_a_name_does_not_split_a_folder_from_its_children() {
        let folders = [folder(1, None, "/a", 0), folder(2, None, "/a-b", 0), folder(3, Some(1), "/a/x", 0)];
        let tree = folder_tree(&folders, &HashSet::new());
        let depths: Vec<usize> = tree.rows.iter().map(|(_, depth)| *depth).collect();
        assert_eq!(depths, [0, 1, 0]);
    }
}
