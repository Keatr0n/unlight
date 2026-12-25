//! Refining the rejects: which photos a "Delete Rejected" covers, and carrying it out. The
//! list is fixed when the dialog opens, so what was counted is what goes. A photo only
//! leaves if every one of its variants is rejected. A file moves to the trash before its
//! catalog entry goes, and once it has moved the entry goes too, so the catalog never keeps
//! a photo whose file is gone.

use crate::trash;
use std::{collections::{BTreeMap, HashSet}, path::Path};
use unlight_catalog::{Catalog, Filter, Flag, LibraryRow, Page, PhotoId, Sort, VariantId};

const PAGE: u64 = 4096;

/// The rejects in one source, and how many of them sit hidden in collapsed stacks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub variants: Vec<VariantId>,
    pub hidden: usize,
}

/// What the sidebar has picked, without the filter bar and its flag filter.
pub fn source_of(filter: &Filter) -> Filter {
    Filter {
        folder: filter.folder,
        collection: filter.collection,
        status: filter.status,
        last_import: filter.last_import,
        no_keywords: filter.no_keywords,
        edited_since: filter.edited_since,
        ..Filter::default()
    }
}

fn all_rows(catalog: &Catalog, filter: &Filter) -> unlight_catalog::Result<Vec<LibraryRow>> {
    let mut rows = Vec::new();
    loop {
        let page = Page { offset: rows.len() as u64, limit: PAGE };
        let got = catalog.query(filter, Sort::default(), page)?;
        let done = (got.len() as u64) < PAGE;
        rows.extend(got);
        if done {
            return Ok(rows);
        }
    }
}

pub fn rejects_in(catalog: &Catalog, filter: &Filter) -> unlight_catalog::Result<Scope> {
    let source = Filter { flag: Some(Flag::Reject), show_stacked: true, ..source_of(filter) };
    let variants: Vec<VariantId> = all_rows(catalog, &source)?.into_iter().map(|row| row.variant).collect();
    let visible = catalog.count(&Filter { show_stacked: false, ..source })?;
    Ok(Scope { hidden: variants.len().saturating_sub(visible as usize), variants })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Everything that left the catalog, copies included.
    pub removed: Vec<VariantId>,
    /// Photos left alone because one of their variants isn't rejected.
    pub kept: usize,
    pub trashed: usize,
    pub failures: Vec<String>,
}

fn is_rejected(variant: &unlight_catalog::Variant, listed: &HashSet<VariantId>) -> bool {
    variant.flag == Flag::Reject && listed.contains(&variant.id)
}

/// Removes the listed variants. With `trash` set, each photo's file and sidecar go to the
/// trash first, and a photo whose file couldn't be moved stays in the catalog. Errors are
/// collected and the rest carries on.
pub fn remove_rejected(catalog: &Catalog, variants: &[VariantId], trash: Option<&Path>) -> Outcome {
    let mut outcome = Outcome::default();
    let listed: HashSet<VariantId> = variants.iter().copied().collect();
    let mut by_photo: BTreeMap<PhotoId, ()> = BTreeMap::new();
    for id in variants {
        match catalog.variant(*id) {
            Ok(variant) => {
                by_photo.insert(variant.photo, ());
            }
            Err(error) => outcome.failures.push(format!("variant {}: {error}", id.0)),
        }
    }
    let date = trash::deletion_date();
    for photo in by_photo.into_keys() {
        if let Err(error) = refine_photo(catalog, photo, &listed, trash, &date, &mut outcome) {
            outcome.failures.push(format!("photo {}: {error}", photo.0));
        }
    }
    outcome
}

fn refine_photo(
    catalog: &Catalog,
    photo: PhotoId,
    listed: &HashSet<VariantId>,
    trash: Option<&Path>,
    date: &str,
    outcome: &mut Outcome,
) -> unlight_catalog::Result<()> {
    let all = catalog.variants_of(photo)?;
    if !all.iter().all(|variant| is_rejected(variant, listed)) {
        outcome.kept += 1;
        for copy in all.iter().filter(|variant| variant.copy_name.is_some() && is_rejected(variant, listed)) {
            catalog.delete_variant(copy.id)?;
            outcome.removed.push(copy.id);
        }
        return Ok(());
    }
    if let Some(trash) = trash {
        let path = catalog.photo(photo)?.path;
        if let Err(error) = trash::trash_file(trash, &path, date) {
            outcome.failures.push(format!("{}: {error}", path.display()));
            return Ok(());
        }
        outcome.trashed += 1;
        let sidecar = unlight_catalog::xmp::sidecar_path(&path);
        if sidecar.exists()
            && let Err(error) = trash::trash_file(trash, &sidecar, date)
        {
            outcome.failures.push(format!("{} (sidecar not moved): {error}", sidecar.display()));
        }
    }
    outcome.removed.extend(all.iter().map(|variant| variant.id));
    catalog.remove_photos(&[photo])?;
    Ok(())
}
