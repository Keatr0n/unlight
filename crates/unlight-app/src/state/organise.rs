//! Organising photos: the Catalog section's views, collections, the Quick Collection, stacks
//! and what dropping photos on a target does. Everything leaves as a `Write`.

use super::{AppState, write::Write};
use crate::store::{RECENT_EDIT_SECONDS, now_seconds};
use std::collections::HashSet;
use unlight_catalog::{CollectionId, Filter, Flag, FolderId, KeywordId, PhotoStatus, VariantId};

/// Photos shot this close together, in seconds, are one burst.
pub const AUTO_STACK_GAP: i64 = 3;

/// Sidebar state that lasts for the session but isn't worth saving: which branches are folded
/// and which collection or keyword is being renamed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourcesState {
    pub folded_folders: HashSet<FolderId>,
    pub folded_sets: HashSet<CollectionId>,
    pub folded_keywords: HashSet<KeywordId>,
    pub renaming: Option<Renaming>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameTarget {
    Collection(CollectionId),
    Keyword(KeywordId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renaming {
    pub target: RenameTarget,
    pub text: String,
}

impl SourcesState {
    pub fn toggle<T: std::hash::Hash + Eq>(set: &mut HashSet<T>, id: T) {
        if !set.remove(&id) {
            set.insert(id);
        }
    }
}

/// A built-in view in the Catalog section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogView {
    All,
    Quick,
    LastImport,
    RecentlyEdited,
    Unflagged,
    NoKeywords,
    Missing,
}

impl CatalogView {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Quick,
        Self::LastImport,
        Self::RecentlyEdited,
        Self::Unflagged,
        Self::NoKeywords,
        Self::Missing,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All Photographs",
            Self::Quick => "Quick Collection",
            Self::LastImport => "Last Import",
            Self::RecentlyEdited => "Recently Edited",
            Self::Unflagged => "Unflagged",
            Self::NoKeywords => "No Keywords",
            Self::Missing => "Missing Photos",
        }
    }

    /// The filter that shows exactly this view, with the filter bar's own settings kept.
    pub fn filter(self, base: &Filter, quick: Option<CollectionId>) -> Filter {
        let mut filter = Filter {
            folder: None,
            collection: None,
            status: None,
            flag: None,
            last_import: false,
            no_keywords: false,
            edited_since: None,
            ..base.clone()
        };
        match self {
            Self::All => {}
            Self::Quick => filter.collection = quick,
            Self::LastImport => filter.last_import = true,
            Self::RecentlyEdited => filter.edited_since = Some(now_seconds() - RECENT_EDIT_SECONDS),
            Self::Unflagged => filter.flag = Some(Flag::Unflagged),
            Self::NoKeywords => filter.no_keywords = true,
            Self::Missing => filter.status = Some(PhotoStatus::Missing),
        }
        filter
    }

    /// Whether `filter` is showing this view and nothing narrower from the sidebar.
    pub fn is_active(self, filter: &Filter, quick: Option<CollectionId>) -> bool {
        if filter.folder.is_some() {
            return false;
        }
        match self {
            Self::All => {
                filter.collection.is_none()
                    && filter.status.is_none()
                    && !filter.last_import
                    && !filter.no_keywords
                    && filter.edited_since.is_none()
            }
            Self::Quick => quick.is_some() && filter.collection == quick,
            Self::LastImport => filter.last_import,
            Self::RecentlyEdited => filter.edited_since.is_some(),
            Self::Unflagged => {
                filter.flag == Some(Flag::Unflagged) && filter.collection.is_none() && filter.status.is_none()
            }
            Self::NoKeywords => filter.no_keywords,
            Self::Missing => filter.status == Some(PhotoStatus::Missing),
        }
    }
}

impl AppState {
    pub fn begin_rename(&mut self, target: RenameTarget, text: String) {
        self.sources.renaming = Some(Renaming { target, text });
    }

    /// Applies the text typed into an inline rename, if it isn't empty.
    pub fn finish_rename(&mut self) {
        let Some(Renaming { target, text }) = self.sources.renaming.take() else {
            return;
        };
        let name = text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.writes.push(match target {
            RenameTarget::Collection(collection) => Write::RenameCollection { collection, name },
            RenameTarget::Keyword(keyword) => Write::RenameKeyword { keyword, name },
        });
    }

    pub fn quick_collection(&self) -> Option<CollectionId> {
        self.lists.collections.iter().find(|collection| collection.quick).map(|collection| collection.id)
    }

    pub fn show_catalog_view(&mut self, view: CatalogView) {
        let filter = view.filter(self.library.filter(), self.quick_collection());
        self.library.set_filter(filter);
    }

    /// `B`: puts the selection in the target collection, or takes it out if it's all there.
    pub fn toggle_quick_collection(&mut self) {
        let ids = self.library.selection();
        if ids.is_empty() {
            return;
        }
        self.writes.push(Write::ToggleTarget(ids));
    }

    pub fn drop_on_collection(&mut self, collection: CollectionId, variants: Vec<VariantId>) {
        if variants.is_empty() {
            return;
        }
        let name = self
            .lists
            .collections
            .iter()
            .find(|each| each.id == collection)
            .map_or_else(String::new, |each| each.name.clone());
        let count = variants.len();
        self.writes.push(Write::AddToCollection { collection, variants });
        self.counts_changed();
        self.notify(format!("Added {} to {name}", crate::state::transfer::count_of(count, "photo", "photos")));
    }

    pub fn drop_on_keyword(&mut self, keyword: KeywordId, variants: Vec<VariantId>) {
        if variants.is_empty() {
            return;
        }
        let name = self
            .lists
            .keywords
            .iter()
            .find(|each| each.id == keyword)
            .map_or_else(String::new, |each| each.name.clone());
        let count = variants.len();
        self.writes.push(Write::TagWithKeyword { variants, keyword });
        self.notify(format!("Tagged {} with {name}", crate::state::transfer::count_of(count, "photo", "photos")));
    }

    pub fn stack_selection(&mut self) {
        let ids = self.library.selection();
        if ids.len() < 2 {
            self.notify("Select two or more photos to stack");
            return;
        }
        self.writes.push(Write::Stack(ids));
    }

    pub fn unstack_selection(&mut self) {
        let ids = self.library.selection();
        if !ids.is_empty() {
            self.writes.push(Write::Unstack(ids));
        }
    }

    /// Collapses the focused photo's stack, or expands it if it's collapsed.
    pub fn toggle_stack_collapsed(&mut self) {
        let Some(stack) = self.focused().and_then(|row| row.stack) else {
            return;
        };
        let variants = self.library.selection();
        self.writes.push(Write::SetStacksCollapsed { variants, collapsed: !stack.collapsed });
    }

    pub fn set_all_stacks_collapsed(&mut self, collapsed: bool) {
        self.writes.push(Write::SetAllStacksCollapsed(collapsed));
    }

    pub fn set_stack_cover(&mut self) {
        if let Some(row) = self.focused().filter(|row| row.stack.is_some()) {
            self.writes.push(Write::SetStackCover(row.variant));
        }
    }

    /// Stacks bursts among the selection, or the whole view if nothing but one photo is
    /// selected.
    pub fn auto_stack(&mut self) {
        let ids = self.library.selection();
        if ids.len() > 1 {
            self.writes.push(Write::AutoStack { variants: ids, gap_seconds: AUTO_STACK_GAP });
        } else {
            let filter = Filter { show_stacked: true, ..self.library.filter().clone() };
            self.writes.push(Write::AutoStackView { filter, gap_seconds: AUTO_STACK_GAP });
        }
    }

    pub fn ask_to_remove_rejected(&mut self) {
        self.effects.push(super::Effect::CountRejects);
    }

    /// What the sidebar is showing, for naming it in a dialog.
    pub fn source_name(&self) -> String {
        let filter = self.library.filter();
        if let Some(folder) = filter.folder {
            let found = self.lists.folders.iter().find(|each| each.id == folder.folder);
            return found.and_then(|each| each.path.file_name()).map_or_else(
                || "this folder".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        }
        if let Some(collection) = filter.collection {
            return self
                .lists
                .collections
                .iter()
                .find(|each| each.id == collection)
                .map_or_else(|| "this collection".to_owned(), |each| each.name.clone());
        }
        let quick = self.quick_collection();
        CatalogView::ALL
            .into_iter()
            .filter(|view| *view != CatalogView::Unflagged)
            .find(|view| *view != CatalogView::All && view.is_active(filter, quick))
            .map_or("All Photographs", CatalogView::name)
            .to_owned()
    }

    pub fn open_reject_dialog(&mut self, scope: crate::reject::Scope) {
        if scope.variants.is_empty() {
            self.notify(format!("No rejected photos in {}", self.source_name()));
            return;
        }
        let source = self.source_name();
        self.dialog = Some(super::Dialog::RemoveRejected {
            trash: false,
            variants: scope.variants,
            hidden: scope.hidden,
            source,
        });
    }

    pub fn remove_rejected(&mut self, variants: Vec<VariantId>, trash: bool) {
        self.dialog = None;
        self.flush_edits();
        self.writes.push(Write::RemoveRejected { variants, trash });
    }

    pub fn show_selection_in_file_manager(&mut self) {
        if let Some(row) = self.focused() {
            let path = row.path.clone();
            self.effects.push(super::Effect::ShowInFileManager(path));
        }
    }

    pub fn stack_with_copies(&mut self) {
        let ids = self.library.selection();
        if !ids.is_empty() {
            self.writes.push(Write::StackWithCopies(ids));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::library::tests::loaded;

    fn state_with(count: u64) -> AppState {
        AppState { library: loaded(count), ..AppState::default() }
    }

    #[test]
    fn views_replace_each_other_but_keep_the_filter_bars_settings() {
        let base = Filter { rating: None, text: Some("x".into()), last_import: true, ..Filter::default() };
        let filter = CatalogView::NoKeywords.filter(&base, None);
        assert!(filter.no_keywords && !filter.last_import);
        assert_eq!(filter.text.as_deref(), Some("x"));
        assert!(CatalogView::NoKeywords.is_active(&filter, None));
        assert!(!CatalogView::All.is_active(&filter, None));
        assert!(CatalogView::All.is_active(&Filter::default(), None));
    }

    #[test]
    fn the_quick_collection_view_needs_its_collection() {
        let quick = Some(CollectionId(4));
        let filter = CatalogView::Quick.filter(&Filter::default(), quick);
        assert_eq!(filter.collection, quick);
        assert!(CatalogView::Quick.is_active(&filter, quick));
        assert!(!CatalogView::Quick.is_active(&Filter::default(), None));
    }

    #[test]
    fn b_toggles_the_selection_in_the_target() {
        let mut state = state_with(3);
        state.library.select(1);
        state.toggle_quick_collection();
        assert_eq!(state.take_writes(), [Write::ToggleTarget(vec![VariantId(1)])]);
    }

    #[test]
    fn stacking_needs_two_photos() {
        let mut state = state_with(3);
        state.library.select(0);
        state.stack_selection();
        assert!(state.take_writes().is_empty());
        state.library.set_selection(vec![VariantId(0), VariantId(1)]);
        state.stack_selection();
        assert_eq!(state.take_writes(), [Write::Stack(vec![VariantId(0), VariantId(1)])]);
    }

    #[test]
    fn dropping_on_a_collection_adds_and_says_so() {
        let mut state = state_with(3);
        state.drop_on_collection(CollectionId(2), vec![VariantId(0), VariantId(1)]);
        assert_eq!(
            state.take_writes(),
            [Write::AddToCollection { collection: CollectionId(2), variants: vec![VariantId(0), VariantId(1)] }]
        );
    }
}
