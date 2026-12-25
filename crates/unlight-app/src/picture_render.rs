//! Draws a variant's current edit as a small picture, from a session that already has the
//! photo on the GPU. Library views use these in place of the camera's embedded preview.

use unlight_catalog::{PreviewSize, RgbaImage, orient};
use unlight_engine::{EngineError, Session, ViewRequest};
use unlight_recipe::Recipe;

/// The size a picture has for `size`: cropped like the edit, fitted to the size's long edge,
/// never enlarged past what the sensor has.
pub fn picture_dimensions(session: &Session, recipe: &Recipe, size: PreviewSize) -> [u32; 2] {
    let [width, height] = session.output_size(recipe);
    let scale = (size.long_edge() as f32 / width.max(height) as f32).min(1.0);
    [width, height].map(|side| ((side as f32 * scale).round() as u32).max(1))
}

/// Renders the edit the way it's shown: cropped, and turned by the camera's flip and then the
/// recipe's own. Zoomed-in detail is never demosaiced for this, so it costs about one
/// slider frame and can't hold the GPU for long.
pub fn render_picture(
    session: &mut Session,
    recipe: &Recipe,
    size: PreviewSize,
    camera_flip: i32,
) -> Result<RgbaImage, EngineError> {
    let [width, height] = picture_dimensions(session, recipe, size);
    let target = session.view_target(width, height);
    session.render_progressive(&recipe.effective(), &ViewRequest::default(), &target, 0)?;
    let mut pixels = session.read_view(&target)?;
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel[3] = 255);
    Ok(orient(RgbaImage { width, height, pixels }, camera_flip, recipe.orientation))
}
