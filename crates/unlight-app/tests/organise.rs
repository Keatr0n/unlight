//! Organising through the real window: dragging photos onto collections and keywords, the
//! Catalog section, stacks and the Quick Collection.

mod support;

use eframe::egui::Key;
use egui_kittest::kittest::Queryable;
use support::{TestApp, drag, library_app, row, save, settle};
use unlight_app::{
    action::Action,
    state::{organise::CatalogView, write::Write},
};
use unlight_catalog::{Filter, Flag};

fn grid(count: u32) -> TestApp {
    let mut app = library_app(count);
    app.state_mut().state.apply(Action::ShowGrid);
    settle(&mut app, |app| app.state.library.count() == Some(u64::from(count)));
    app
}

fn flush_and_wait_for_lists(app: &mut TestApp, ready: impl Fn(&unlight_app::state::AppState) -> bool) {
    app.state().store.flush();
    settle(app, |app| ready(&app.state));
}

fn make_collection(app: &mut TestApp, name: &str) {
    app.state_mut().state.writes.push(Write::NewCollection { name: name.into(), parent: None, is_set: false });
    flush_and_wait_for_lists(app, |state| state.lists.collections.iter().any(|each| each.name == name));
}

fn members(app: &TestApp, name: &str) -> usize {
    let id = app.state().state.lists.collections.iter().find(|each| each.name == name).unwrap().id;
    let filter = Filter { collection: Some(id), ..Filter::default() };
    app.state().store.catalog.count(&filter).unwrap() as usize
}

fn card_of(app: &TestApp, index: usize) -> eframe::egui::Rect {
    let name = row(app, index).path.file_name().unwrap().to_string_lossy().into_owned();
    let mut cards: Vec<_> = app.query_all_by_label(&name).map(|node| node.rect()).collect();
    cards.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    *cards.first().expect("a card on screen")
}

#[test]
fn dragging_a_photo_onto_a_collection_adds_it() {
    let mut app = grid(3);
    make_collection(&mut app, "Best");
    app.step();
    let from = card_of(&app, 1).center();
    let to = app.get_by_label("Best").rect().center();
    drag(&mut app, from, to);
    app.state().store.flush();
    assert_eq!(members(&app, "Best"), 1);
    assert_eq!(app.state().state.library.selection(), vec![row(&app, 1).variant], "the carried photo is selected");
}

#[test]
fn dragging_a_selected_photo_carries_the_whole_selection() {
    let mut app = grid(4);
    make_collection(&mut app, "Pair");
    let ids = vec![row(&app, 0).variant, row(&app, 1).variant, row(&app, 2).variant];
    app.state_mut().state.library.set_selection(ids);
    app.step();
    let from = card_of(&app, 1).center();
    let to = app.get_by_label("Pair").rect().center();
    drag(&mut app, from, to);
    app.state().store.flush();
    assert_eq!(members(&app, "Pair"), 3);
}

#[test]
fn dragging_a_photo_onto_a_keyword_tags_it() {
    let mut app = grid(2);
    let variant = row(&app, 0).variant;
    app.state().store.catalog.create_keyword(None, "harbour").unwrap();
    app.state_mut().state.counts_changed();
    app.state().store.request_lists();
    settle(&mut app, |app| !app.state.lists.keywords.is_empty());
    let from = card_of(&app, 0).center();
    let to = app.get_by_label("harbour").rect().center();
    drag(&mut app, from, to);
    app.state().store.flush();
    let tags = app.state().store.catalog.keywords_of(variant).unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].name, "harbour");
}

#[test]
fn a_press_on_the_grid_without_moving_still_selects() {
    let mut app = grid(3);
    let target = card_of(&app, 2).center();
    app.hover_at(target);
    app.step();
    app.drag_at(target);
    app.drop_at(target);
    app.step();
    assert_eq!(app.state().state.library.selection(), vec![row(&app, 2).variant]);
}

#[test]
fn b_adds_to_the_quick_collection_and_again_takes_it_out() {
    let mut app = grid(3);
    app.key_press(Key::B);
    app.step();
    flush_and_wait_for_lists(&mut app, |state| state.lists.catalog_counts.quick == 1);
    assert!(app.state().state.quick_collection().is_some());
    app.key_press(Key::B);
    app.step();
    flush_and_wait_for_lists(&mut app, |state| state.lists.catalog_counts.quick == 0);
}

#[test]
fn the_catalog_section_counts_and_filters() {
    let mut app = grid(4);
    app.key_press(Key::P);
    app.step();
    app.state().store.flush();
    flush_and_wait_for_lists(&mut app, |state| state.lists.catalog_counts.unflagged == 3);
    let counts = app.state().state.lists.catalog_counts.clone();
    assert_eq!((counts.all, counts.missing, counts.no_keywords), (4, 0, 4));
    app.state_mut().state.show_catalog_view(CatalogView::Unflagged);
    settle(&mut app, |app| {
        let first = app.state.library.row(0);
        app.state.library.count() == Some(3) && first.is_some_and(|row| row.flag == Flag::Unflagged)
    });
    app.state_mut().state.show_catalog_view(CatalogView::All);
    settle(&mut app, |app| app.state.library.count() == Some(4));
    save(&mut app, "organise-sidebar");
}

#[test]
fn stacking_hides_the_rest_and_rating_the_cover_leaves_the_rest_alone() {
    let mut app = grid(4);
    let ids: Vec<_> = (0..3).map(|index| row(&app, index).variant).collect();
    app.state_mut().state.library.set_selection(ids.clone());
    app.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::G);
    app.step();
    app.state().store.flush();
    // The count can land a frame before the rows it goes with.
    settle(&mut app, |app| {
        let cover = app.state.library.row(0).and_then(|row| row.stack);
        app.state.library.count() == Some(2) && cover.is_some_and(|stack| stack.size == 3)
    });
    app.state_mut().state.library.select(0);
    app.key_press(Key::Num4);
    app.step();
    app.state().store.flush();
    let catalog = &app.state().store.catalog;
    assert_eq!(catalog.variant(ids[0]).unwrap().rating, 4);
    assert_eq!(catalog.variant(ids[1]).unwrap().rating, 0);
    app.key_press(Key::S);
    app.step();
    settle(&mut app, |app| app.state.library.count() == Some(4));
    app.key_press_modifiers(eframe::egui::Modifiers::COMMAND | eframe::egui::Modifiers::SHIFT, Key::G);
    app.step();
    app.state().store.flush();
    settle(&mut app, |app| app.state.library.len() == 4 && app.state.library.row(0).is_some_and(|row| row.stack.is_none()));
}

#[test]
fn the_filter_bar_fits_one_row_at_full_width_and_wraps_when_narrow() {
    for (name, width) in [("filter-bar-1600", 1600.0), ("filter-bar-960", 960.0)] {
        let fixture = support::Fixture::with_photos(3);
        let store = fixture.store();
        fixture.scan(&store);
        let mut app = support::open_app(fixture, store, eframe::egui::vec2(width, 700.0), 1.0, |_| {});
        settle(&mut app, |app| app.state.edit().is_some());
        app.state_mut().state.apply(Action::ShowGrid);
        app.step();
        app.step();
        save(&mut app, name);
    }
}
