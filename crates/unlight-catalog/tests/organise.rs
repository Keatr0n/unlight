//! Collection sets, the Quick Collection, stacks and the catalog-section filters.

mod common;

use common::{SyntheticRaw, TestCatalog};
use unlight_catalog::{Catalog, CollectionId, Error, Filter, Page, Sort, VariantId};

const ALL: Page = Page { offset: 0, limit: 10_000 };

/// Photos shot at the given seconds past noon, named `P0.dng`, `P1.dng`, and so on.
fn library(seconds: &[u32]) -> (TestCatalog, Vec<VariantId>) {
    let test = TestCatalog::new();
    for (index, second) in seconds.iter().enumerate() {
        SyntheticRaw {
            captured: format!("2024:05:01 12:{:02}:{:02}", second / 60, second % 60),
            seed: index as u32,
            ..SyntheticRaw::default()
        }
        .write(&test.path(&format!("shoot/P{index}.dng")));
    }
    test.scan();
    let rows = test.catalog.query(&Filter::default(), Sort::default(), ALL).unwrap();
    let ids = (0..seconds.len())
        .map(|index| {
            let name = format!("P{index}.dng");
            rows.iter().find(|row| row.path.ends_with(&name)).unwrap().variant
        })
        .collect();
    (test, ids)
}

fn shown(catalog: &Catalog, filter: &Filter) -> Vec<VariantId> {
    let rows = catalog.query(filter, Sort::default(), ALL).unwrap();
    assert_eq!(catalog.count(filter).unwrap(), rows.len() as u64);
    rows.into_iter().map(|row| row.variant).collect()
}

fn collection_named(catalog: &Catalog, name: &str) -> CollectionId {
    catalog.collections().unwrap().into_iter().find(|each| each.name == name).unwrap().id
}

#[test]
fn collections_nest_inside_sets_and_cycles_are_refused() {
    let (test, _) = library(&[0]);
    let catalog = &test.catalog;
    let trips = catalog.create_collection_in("Trips", None, true).unwrap();
    let inner = catalog.create_collection_in("Inner", Some(trips), true).unwrap();
    let paris = catalog.create_collection_in("Paris", Some(inner), false).unwrap();
    assert!(matches!(catalog.move_collection(trips, Some(inner)), Err(Error::BadParent)));
    assert!(matches!(catalog.move_collection(trips, Some(trips)), Err(Error::BadParent)));
    assert!(matches!(catalog.move_collection(inner, Some(paris)), Err(Error::BadParent)));
    catalog.move_collection(paris, Some(trips)).unwrap();
    let list = catalog.collections().unwrap();
    assert_eq!(list.iter().find(|each| each.id == paris).unwrap().parent, Some(trips));
    catalog.move_collection(paris, None).unwrap();
}

#[test]
fn deleting_a_set_lets_its_collections_float_up() {
    let (test, _) = library(&[0]);
    let catalog = &test.catalog;
    let set = catalog.create_collection_in("Set", None, true).unwrap();
    let child = catalog.create_collection_in("Child", Some(set), false).unwrap();
    catalog.delete_collection(set).unwrap();
    let kept = catalog.collections().unwrap().into_iter().find(|each| each.id == child).unwrap();
    assert_eq!(kept.parent, None);
}

#[test]
fn photos_only_go_into_manual_collections() {
    let (test, ids) = library(&[0]);
    let catalog = &test.catalog;
    let set = catalog.create_collection_in("Set", None, true).unwrap();
    assert!(matches!(catalog.add_to_collection(set, &ids), Err(Error::NotManual)));
}

#[test]
fn duplicating_a_collection_copies_its_members() {
    let (test, ids) = library(&[0, 1]);
    let catalog = &test.catalog;
    let original = catalog.create_collection("Best").unwrap();
    catalog.add_to_collection(original, &ids).unwrap();
    let copy = catalog.duplicate_collection(original).unwrap();
    assert_eq!(collection_named(catalog, "Best copy"), copy);
    let filter = Filter { collection: Some(copy), ..Filter::default() };
    assert_eq!(shown(catalog, &filter).len(), 2);
    let counts = catalog.collection_counts().unwrap();
    assert_eq!((counts[&original], counts[&copy]), (2, 2));
}

#[test]
fn the_quick_collection_is_one_collection_and_the_target_is_remembered() {
    let (test, _) = library(&[0]);
    let catalog = &test.catalog;
    let quick = catalog.quick_collection().unwrap();
    assert_eq!(catalog.quick_collection().unwrap(), quick);
    assert!(catalog.collections().unwrap().iter().any(|each| each.id == quick && each.quick));
    assert_eq!(catalog.target_collection().unwrap(), None);
    let other = catalog.create_collection("Other").unwrap();
    catalog.set_target_collection(Some(other)).unwrap();
    assert_eq!(catalog.target_collection().unwrap(), Some(other));
    catalog.set_target_collection(None).unwrap();
    assert_eq!(catalog.target_collection().unwrap(), None);
}

#[test]
fn a_collapsed_stack_shows_only_its_cover_and_counts_its_members() {
    let (test, ids) = library(&[0, 1, 2, 100]);
    let catalog = &test.catalog;
    let stack = catalog.stack(&ids[0..3]).unwrap().unwrap();
    assert_eq!(shown(catalog, &Filter::default()), [ids[0], ids[3]]);
    let rows = catalog.query(&Filter::default(), Sort::default(), ALL).unwrap();
    let info = rows[0].stack.unwrap();
    assert_eq!((info.id, info.size, info.collapsed, info.cover), (stack, 3, true, true));
    let everything = Filter { show_stacked: true, ..Filter::default() };
    assert_eq!(shown(catalog, &everything).len(), 4);
    catalog.set_stacks_collapsed(&[ids[1]], false).unwrap();
    assert_eq!(shown(catalog, &Filter::default()).len(), 4);
    catalog.set_stacks_collapsed(&[ids[1]], true).unwrap();
    catalog.set_stack_cover(ids[2]).unwrap();
    assert_eq!(shown(catalog, &Filter::default()), [ids[2], ids[3]]);
    catalog.unstack(&[ids[1]]).unwrap();
    assert_eq!(shown(catalog, &Filter::default()).len(), 4);
}

#[test]
fn stacking_merges_stacks_and_removal_dissolves_small_ones() {
    let (test, ids) = library(&[0, 1, 2, 3]);
    let catalog = &test.catalog;
    catalog.stack(&ids[0..2]).unwrap();
    catalog.stack(&ids[1..4]).unwrap();
    assert_eq!(shown(catalog, &Filter::default()), [ids[0]]);
    let photos: Vec<_> = (1..4)
        .map(|index| catalog.variant(ids[index]).unwrap().photo)
        .collect();
    catalog.remove_photos(&photos[0..2]).unwrap();
    assert_eq!(shown(catalog, &Filter::default()), [ids[0]], "two are left and still stacked");
    catalog.remove_photos(&photos[2..3]).unwrap();
    let rows = catalog.query(&Filter::default(), Sort::default(), ALL).unwrap();
    assert_eq!(rows.len(), 1, "one photo left, so the stack dissolves");
    assert!(rows[0].stack.is_none());
}

#[test]
fn removing_a_stacks_cover_promotes_another_member() {
    let (test, ids) = library(&[0, 1, 2]);
    let catalog = &test.catalog;
    catalog.stack(&ids).unwrap();
    let photo = catalog.variant(ids[0]).unwrap().photo;
    catalog.remove_photos(&[photo]).unwrap();
    assert_eq!(shown(catalog, &Filter::default()).len(), 1);
}

#[test]
fn auto_stack_groups_shots_within_the_gap() {
    let (test, ids) = library(&[0, 1, 2, 60, 61, 200]);
    let catalog = &test.catalog;
    assert_eq!(catalog.auto_stack(&ids, 5).unwrap(), 2);
    assert_eq!(shown(catalog, &Filter::default()).len(), 3);
    assert_eq!(catalog.auto_stack(&ids, 5).unwrap(), 0, "stacked photos are left alone");
}

#[test]
fn virtual_copies_stack_with_their_master() {
    let (test, ids) = library(&[0, 1]);
    let catalog = &test.catalog;
    let copy = catalog.create_virtual_copy(ids[0]).unwrap();
    assert_eq!(catalog.stack_with_copies(&[ids[0]]).unwrap(), 1);
    let shown = shown(catalog, &Filter::default());
    assert!(shown.contains(&ids[0]) && !shown.contains(&copy));
}

#[test]
fn the_last_import_is_the_newest_scan() {
    let (test, ids) = library(&[0, 1]);
    let catalog = &test.catalog;
    let last = Filter { last_import: true, ..Filter::default() };
    assert_eq!(shown(catalog, &last).len(), 2);
    SyntheticRaw { seed: 9, ..SyntheticRaw::default() }.write(&test.path("shoot/new.dng"));
    test.scan();
    let newest = shown(catalog, &last);
    assert_eq!(newest.len(), 1);
    assert!(!ids.contains(&newest[0]));
}

#[test]
fn photos_without_keywords_and_recent_edits_have_their_own_filters() {
    let (test, ids) = library(&[0, 1]);
    let catalog = &test.catalog;
    let keyword = catalog.create_keyword(None, "sea").unwrap();
    catalog.add_keyword(&ids[0..1], keyword).unwrap();
    let bare = Filter { no_keywords: true, ..Filter::default() };
    assert_eq!(shown(catalog, &bare), [ids[1]]);
    let mut recipe = catalog.variant(ids[0]).unwrap().recipe;
    recipe.basic.exposure = 1.0;
    catalog.save_recipe(ids[0], &recipe, "Exposure").unwrap();
    let recent = Filter { edited_since: Some(0), ..Filter::default() };
    assert_eq!(shown(catalog, &recent), [ids[0]]);
    let future = Filter { edited_since: Some(i64::MAX), ..Filter::default() };
    assert!(shown(catalog, &future).is_empty());
}

#[test]
fn several_labels_match_any_and_none_means_unlabelled() {
    use unlight_catalog::Label;
    let (test, ids) = library(&[0, 1, 2]);
    let catalog = &test.catalog;
    catalog.set_label(&ids[0..1], Label::Red).unwrap();
    catalog.set_label(&ids[1..2], Label::Blue).unwrap();
    let either = Filter { labels: vec![Label::Red, Label::Blue], ..Filter::default() };
    assert_eq!(shown(catalog, &either), [ids[0], ids[1]]);
    let unlabelled = Filter { labels: vec![Label::None], ..Filter::default() };
    assert_eq!(shown(catalog, &unlabelled), [ids[2]]);
    let mixed = Filter { labels: vec![Label::None, Label::Red], ..Filter::default() };
    assert_eq!(shown(catalog, &mixed).len(), 2);
}

#[test]
fn import_order_and_camera_are_sort_keys() {
    use unlight_catalog::SortKey;
    let (test, ids) = library(&[30, 20, 10]);
    let catalog = &test.catalog;
    let order = |key, descending| -> Vec<VariantId> {
        let sort = Sort { key, descending };
        catalog.query(&Filter::default(), sort, ALL).unwrap().into_iter().map(|row| row.variant).collect()
    };
    let by_import = order(SortKey::ImportOrder, false);
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(by_import, expected);
    let mut reversed = expected;
    reversed.reverse();
    assert_eq!(order(SortKey::ImportOrder, true), reversed);
    assert_eq!(order(SortKey::Camera, false).len(), 3);
}

#[test]
fn deleting_the_target_collection_clears_the_target() {
    let (test, _) = library(&[0]);
    let catalog = &test.catalog;
    let other = catalog.create_collection("Other").unwrap();
    catalog.set_target_collection(Some(other)).unwrap();
    catalog.delete_collection(other).unwrap();
    assert_eq!(catalog.target_collection().unwrap(), None);
    let kept = catalog.create_collection("Kept").unwrap();
    catalog.set_target_collection(Some(kept)).unwrap();
    let doomed = catalog.create_collection("Doomed").unwrap();
    catalog.delete_collection(doomed).unwrap();
    assert_eq!(catalog.target_collection().unwrap(), Some(kept));
}
