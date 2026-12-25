//! Everything that changes the catalog. State only produces these; the store applies them in
//! order on its writer thread, so the UI never waits on a write.

use super::clipboard::CopiedSettings;
use unlight_catalog::{
    CollectionId, Filter, Flag, FolderId, KeywordId, Label, PartialRecipe, PhotoId, PresetId, SmartRules, SnapshotId,
    VariantId,
};
use unlight_recipe::{Orientation, Recipe};

#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    SaveRecipe {
        variant: VariantId,
        recipe: Box<Recipe>,
        label: String,
    },
    /// Adds the file a job made from `source` to the catalog, starting from the recipe
    /// `source` has when this runs, with noise reduction taken out, and with its rating, flag,
    /// label, keywords and collections. One transaction, so it happens whole or not at all.
    AddDenoised {
        path: std::path::PathBuf,
        source: VariantId,
        /// Whether to move the user to the new photo, because they were waiting for it.
        select: bool,
    },
    /// Adds a mask to a variant that isn't open for editing, such as an AI selection that
    /// finished after the user moved on to another photo.
    AppendMask {
        variant: VariantId,
        mask: Box<unlight_recipe::Mask>,
    },
    Undo(VariantId),
    Redo(VariantId),
    GoToStep(VariantId, i64),
    CreateSnapshot {
        variant: VariantId,
        name: String,
    },
    DeleteSnapshot {
        variant: VariantId,
        snapshot: SnapshotId,
    },
    SetFlag(Vec<VariantId>, Flag),
    SetRating(Vec<VariantId>, u8),
    SetLabel(Vec<VariantId>, Label),
    VirtualCopy(VariantId),
    /// Turns or flips variants that aren't open for editing.
    TurnVariants {
        variants: Vec<VariantId>,
        turn: Orientation,
    },
    /// Takes variants out of the catalog. A master takes its photo and any copies with it.
    RemoveVariants(Vec<VariantId>),
    /// Takes a folder, its subfolders and their photos out of the catalog.
    RemoveFolder(FolderId),
    PasteSettings {
        variants: Vec<VariantId>,
        settings: Box<CopiedSettings>,
    },
    AddKeywords {
        variants: Vec<VariantId>,
        names: Vec<String>,
    },
    RemoveKeyword {
        variants: Vec<VariantId>,
        keyword: KeywordId,
    },
    CreateCollection {
        name: String,
        variants: Vec<VariantId>,
    },
    AddToCollection {
        collection: CollectionId,
        variants: Vec<VariantId>,
    },
    RemoveFromCollection {
        collection: CollectionId,
        variants: Vec<VariantId>,
    },
    SaveSmartCollection {
        existing: Option<CollectionId>,
        name: String,
        rules: SmartRules,
    },
    DeleteCollection(CollectionId),
    NewCollection {
        name: String,
        parent: Option<CollectionId>,
        is_set: bool,
    },
    RenameCollection {
        collection: CollectionId,
        name: String,
    },
    MoveCollection {
        collection: CollectionId,
        parent: Option<CollectionId>,
    },
    DuplicateCollection(CollectionId),
    /// Where `B` sends photos. `None` is the Quick Collection.
    SetTargetCollection(Option<CollectionId>),
    /// Adds the photos to the target collection, or takes them out if every one is already in.
    ToggleTarget(Vec<VariantId>),
    EmptyCollection(CollectionId),
    /// Drops onto the Quick Collection, which may not exist yet.
    AddToQuick(Vec<VariantId>),
    /// Tags photos with an existing keyword, as when they're dropped on it.
    TagWithKeyword {
        variants: Vec<VariantId>,
        keyword: KeywordId,
    },
    RenameKeyword {
        keyword: KeywordId,
        name: String,
    },
    DeleteKeyword(KeywordId),
    MergeKeyword {
        from: KeywordId,
        into: KeywordId,
    },
    Stack(Vec<VariantId>),
    Unstack(Vec<VariantId>),
    SetStacksCollapsed {
        variants: Vec<VariantId>,
        collapsed: bool,
    },
    SetAllStacksCollapsed(bool),
    SetStackCover(VariantId),
    AutoStack {
        variants: Vec<VariantId>,
        gap_seconds: i64,
    },
    StackWithCopies(Vec<VariantId>),
    /// Takes every rejected photo out of the catalog, and its file to the trash if asked.
    RemoveRejected {
        variants: Vec<VariantId>,
        trash: bool,
    },
    /// Auto-stacks everything a filter matches, which can be more than is loaded.
    AutoStackView {
        filter: Filter,
        gap_seconds: i64,
    },
    SavePreset {
        group: String,
        name: String,
        settings: PartialRecipe,
    },
    DeletePreset(PresetId),
    /// Settles a sidecar conflict, one way or the other.
    ResolveSidecar {
        photo: PhotoId,
        keep_catalog: bool,
    },
}
