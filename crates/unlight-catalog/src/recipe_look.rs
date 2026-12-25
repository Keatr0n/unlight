//! What a recipe looks like from outside the recipe table: whether it needs a rendered
//! picture, which one, and whether it crops. These are kept beside each stored recipe, so
//! a page of library rows can say which picture it wants without reading any recipe JSON,
//! which can run to a megabyte of brush dabs.

use rusqlite::{Connection, params};
use unlight_recipe::{Crop, Orientation, Recipe};
use xxhash_rust::xxh3::xxh3_64;

/// Marks a stored recipe whose columns still have to be worked out, as a catalog from before
/// they existed has.
pub(crate) const UNKNOWN: i64 = -1;

/// The columns kept beside a stored recipe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub render_hash: Option<u64>,
    pub cropped: bool,
    pub orientation: Orientation,
}

/// Identifies the picture a recipe renders to, or `None` when the embedded preview already
/// shows it. A different way up alone doesn't need a render: turning the embedded preview is
/// instant. Panels switched off count as the defaults they act as, and the process version
/// is part of the recipe, so a change in how recipes render makes every key new.
pub fn render_hash(recipe: &Recipe) -> Option<u64> {
    let effective = recipe.effective();
    let upright = Recipe { orientation: Orientation::Normal, ..effective.clone() };
    if upright == Recipe::default() {
        return None;
    }
    let json = serde_json::to_vec(&effective).unwrap_or_default();
    Some(xxh3_64(&json).max(1))
}

pub fn is_cropped(recipe: &Recipe) -> bool {
    recipe.crop != Crop::default()
}

impl Look {
    pub(crate) fn of(recipe: &Recipe) -> Self {
        Self {
            render_hash: render_hash(recipe),
            cropped: is_cropped(recipe),
            orientation: recipe.orientation,
        }
    }

    pub(crate) fn of_json(json: &str) -> Self {
        serde_json::from_str::<Recipe>(json).map(|recipe| Self::of(&recipe)).unwrap_or(Self {
            render_hash: None,
            cropped: false,
            orientation: Orientation::Normal,
        })
    }

    pub(crate) fn hash_column(&self) -> Option<i64> {
        self.render_hash.map(|hash| hash as i64)
    }

    pub(crate) fn orientation_column(&self) -> Option<String> {
        (!self.orientation.is_normal())
            .then(|| serde_json::to_value(self.orientation).ok()?.as_str().map(str::to_owned))
            .flatten()
    }
}

/// Fills in the columns for recipes stored before they existed. Runs on every open, and costs
/// nothing once there is nothing left to fill.
pub(crate) fn backfill(conn: &mut Connection) -> crate::Result<()> {
    let pending: Vec<(i64, String)> = {
        let mut statement =
            conn.prepare("SELECT variant_id, recipe FROM variant_recipes WHERE cropped = ?1")?;
        let rows = statement.query_map([UNKNOWN], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if pending.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    {
        let mut update = tx.prepare(
            "UPDATE variant_recipes SET render_hash = ?2, cropped = ?3, orientation = ?4
             WHERE variant_id = ?1",
        )?;
        for (id, json) in pending {
            let look = Look::of_json(&json);
            update.execute(params![id, look.hash_column(), look.cropped, look.orientation_column()])?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use unlight_recipe::Panel;

    fn brighter() -> Recipe {
        let mut recipe = Recipe::default();
        recipe.basic.exposure = 1.0;
        recipe
    }

    #[test]
    fn an_untouched_recipe_needs_no_render() {
        assert_eq!(render_hash(&Recipe::default()), None);
    }

    #[test]
    fn turning_alone_needs_no_render() {
        let turned = Recipe { orientation: Orientation::RotateCw, ..Recipe::default() };
        assert_eq!(render_hash(&turned), None);
    }

    #[test]
    fn different_edits_have_different_keys_and_the_same_edit_the_same() {
        assert_ne!(render_hash(&brighter()), None);
        assert_eq!(render_hash(&brighter()), render_hash(&brighter()));
        let mut darker = brighter();
        darker.basic.exposure = -1.0;
        assert_ne!(render_hash(&brighter()), render_hash(&darker));
    }

    #[test]
    fn turning_an_edited_photo_changes_its_key() {
        let turned = Recipe { orientation: Orientation::Rotate180, ..brighter() };
        assert_ne!(render_hash(&brighter()), render_hash(&turned));
    }

    #[test]
    fn a_switched_off_panel_renders_as_if_it_were_default() {
        let mut recipe = Recipe::default();
        recipe.effects.vignette.amount = -40.0;
        recipe.disabled_panels.push(Panel::Effects);
        assert_eq!(render_hash(&recipe), None);
    }

    #[test]
    fn a_crop_is_noticed() {
        assert!(!is_cropped(&Recipe::default()));
        let mut recipe = Recipe::default();
        recipe.crop.left = 0.1;
        assert!(is_cropped(&recipe));
    }
}
