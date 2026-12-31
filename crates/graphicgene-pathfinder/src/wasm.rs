//! The page's entry point: the shapes as SVG path data in, the result out.
//! Plain arrays rather than JSON, to keep a JSON parser out of the module.

use kurbo::BezPath;
use wasm_bindgen::prelude::*;

use crate::{Combine, Shape, combine as combine_shapes, divide as divide_shape};

/// Combine shapes — `paths` as SVG path data, back to front, on the page,
/// with `even_odd` saying which fill even-odd (1) — `how` (`unite`,
/// `minusFront`, `intersect`, `exclude`). Returns the result's SVG path
/// data, or an empty string when nothing is left.
#[wasm_bindgen]
pub fn combine(paths: Vec<String>, even_odd: &[u8], how: &str) -> Result<String, JsError> {
    let how = Combine::from_name(how).ok_or_else(|| JsError::new("unknown way to combine"))?;
    let mut shapes = Vec::with_capacity(paths.len());
    for (i, d) in paths.iter().enumerate() {
        shapes.push(Shape {
            path: BezPath::from_svg(d).map_err(|e| JsError::new(&e.to_string()))?,
            even_odd: even_odd.get(i).is_some_and(|&b| b != 0),
        });
    }
    Ok(combine_shapes(&shapes, how).map_or_else(String::new, |p| p.to_svg()))
}

/// Cut a shape — SVG path data on the page, `even_odd` or not — apart along
/// `line`. Returns its pieces' SVG path data; fewer than two when the line
/// does not cut it.
#[wasm_bindgen]
pub fn divide(path: &str, even_odd: bool, line: &str) -> Result<Vec<String>, JsError> {
    let read = |d: &str| BezPath::from_svg(d).map_err(|e| JsError::new(&e.to_string()));
    let shape = Shape {
        path: read(path)?,
        even_odd,
    };
    let pieces = divide_shape(&shape, &read(line)?);
    Ok(pieces.iter().map(BezPath::to_svg).collect())
}
