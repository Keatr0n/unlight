//! Refining the rejects against a real catalog and real files. The trash is always a temp
//! directory handed in, never the user's.

mod support;

use std::fs;
use support::Fixture;
use unlight_app::reject::{self, remove_rejected};
use unlight_catalog::{Catalog, Filter, Flag, FolderFilter, Page, Sort, VariantId};

fn rows(catalog: &Catalog) -> Vec<unlight_catalog::LibraryRow> {
    let filter = Filter { show_stacked: true, ..Filter::default() };
    catalog.query(&filter, Sort::default(), Page { offset: 0, limit: 1000 }).unwrap()
}

fn variant_of(catalog: &Catalog, name: &str) -> VariantId {
    rows(catalog).into_iter().find(|row| row.path.ends_with(name)).unwrap().variant
}

fn library() -> (Fixture, std::sync::Arc<unlight_app::store::Store>) {
    let fixture = Fixture::with_photos(3);
    fs::create_dir_all(fixture.photos.join("sub")).unwrap();
    fixture.add_photo(10, "sub/far-0.dng");
    fixture.add_photo(11, "sub/far-1.dng");
    let store = fixture.store();
    fixture.scan(&store);
    (fixture, store)
}

#[test]
fn only_the_rejects_in_the_current_folder_are_listed() {
    let (fixture, store) = library();
    let catalog = &store.catalog;
    let reject = |name: &str| catalog.set_flag(&[variant_of(catalog, name)], Flag::Reject).unwrap();
    reject("photo-000.dng");
    reject("far-0.dng");
    let sub = catalog.folders().unwrap().into_iter().find(|folder| folder.path.ends_with("sub")).unwrap();
    let view = Filter {
        folder: Some(FolderFilter { folder: sub.id, include_subfolders: true }),
        flag: Some(Flag::Pick),
        text: Some("nothing matches this".into()),
        ..Filter::default()
    };
    let scope = reject::rejects_in(catalog, &view).unwrap();
    assert_eq!(scope.variants, [variant_of(catalog, "far-0.dng")], "the bar's flag and text are ignored");
    let everywhere = reject::rejects_in(catalog, &Filter::default()).unwrap();
    assert_eq!(everywhere.variants.len(), 2);
    drop(fixture);
}

#[test]
fn rejects_folded_into_stacks_are_listed_and_counted_as_hidden() {
    let (_fixture, store) = library();
    let catalog = &store.catalog;
    let ids = [variant_of(catalog, "photo-000.dng"), variant_of(catalog, "photo-001.dng")];
    catalog.stack(&ids).unwrap();
    let covered = catalog.query(&Filter::default(), Sort::default(), Page { offset: 0, limit: 10 }).unwrap();
    let cover = covered.iter().find(|row| row.stack.is_some_and(|stack| stack.cover)).unwrap().variant;
    catalog.set_flag(&ids, Flag::Reject).unwrap();
    let scope = reject::rejects_in(catalog, &Filter::default()).unwrap();
    assert_eq!(scope.variants.len(), 2);
    assert_eq!(scope.hidden, 1);
    assert!(scope.variants.contains(&cover));
}

#[test]
fn a_photo_with_a_copy_that_is_not_rejected_is_kept_whole() {
    let (fixture, store) = library();
    let catalog = &store.catalog;
    let master = variant_of(catalog, "photo-000.dng");
    let copy = catalog.create_virtual_copy(master).unwrap();
    catalog.set_flag(&[master], Flag::Reject).unwrap();
    let trash = fixture.dir.path().join("Trash");
    let outcome = remove_rejected(catalog, &[master], Some(&trash));
    assert_eq!(outcome.kept, 1);
    assert!(outcome.removed.is_empty());
    assert!(fixture.photos.join("photo-000.dng").exists());
    assert!(catalog.variant(copy).is_ok() && catalog.variant(master).is_ok());
    assert!(!trash.exists());
}

#[test]
fn a_rejected_copy_of_a_kept_photo_goes_alone_and_a_fully_rejected_photo_is_trashed() {
    let (fixture, store) = library();
    let catalog = &store.catalog;
    let master = variant_of(catalog, "photo-000.dng");
    let copy = catalog.create_virtual_copy(master).unwrap();
    catalog.set_flag(&[copy], Flag::Reject).unwrap();
    let whole = variant_of(catalog, "photo-001.dng");
    catalog.set_flag(&[whole], Flag::Reject).unwrap();
    let trash = fixture.dir.path().join("Trash");
    let outcome = remove_rejected(catalog, &[copy, whole], Some(&trash));
    assert_eq!((outcome.kept, outcome.trashed), (1, 1));
    assert!(catalog.variant(copy).is_err());
    assert!(catalog.variant(master).is_ok());
    assert!(fixture.photos.join("photo-000.dng").exists());
    assert!(!fixture.photos.join("photo-001.dng").exists());
    assert!(trash.join("files/photo-001.dng").exists());
    assert!(catalog.variant(whole).is_err());
}

#[test]
fn a_file_that_cannot_be_moved_stays_and_the_rest_carry_on() {
    let (fixture, store) = library();
    let catalog = &store.catalog;
    let stuck = variant_of(catalog, "photo-000.dng");
    let fine = variant_of(catalog, "photo-001.dng");
    catalog.set_flag(&[stuck, fine], Flag::Reject).unwrap();
    fs::remove_file(fixture.photos.join("photo-000.dng")).unwrap();
    let trash = fixture.dir.path().join("Trash");
    let outcome = remove_rejected(catalog, &[stuck, fine], Some(&trash));
    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(outcome.removed, [fine]);
    assert!(catalog.variant(stuck).is_ok(), "its file couldn't be moved, so the entry stays");
    assert!(catalog.variant(fine).is_err());
}

#[test]
fn the_sidecar_goes_with_its_raw() {
    let (fixture, store) = library();
    let catalog = &store.catalog;
    let id = variant_of(catalog, "photo-002.dng");
    catalog.set_flag(&[id], Flag::Reject).unwrap();
    let sidecar = fixture.photos.join("photo-002.xmp");
    fs::write(&sidecar, "<x/>").unwrap();
    let trash = fixture.dir.path().join("Trash");
    let outcome = remove_rejected(catalog, &[id], Some(&trash));
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert!(!sidecar.exists());
    assert!(trash.join("files/photo-002.xmp").exists());
}

#[test]
fn without_trash_only_the_catalog_changes() {
    let (fixture, store) = library();
    let catalog = &store.catalog;
    let id = variant_of(catalog, "photo-002.dng");
    catalog.set_flag(&[id], Flag::Reject).unwrap();
    let outcome = remove_rejected(catalog, &[id], None);
    assert_eq!(outcome.removed, [id]);
    assert!(fixture.photos.join("photo-002.dng").exists());
}
