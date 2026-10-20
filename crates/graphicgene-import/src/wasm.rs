//! The page's entry point: one call, the SVG's text in, JSON out.

use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::{Skipped, read};

#[derive(Serialize)]
struct Output {
    /// A project file of the SVG alone, for opening it.
    project: String,
    /// Its layers as clipboard text, for pasting them; `None` when nothing
    /// in it could be read.
    clipboard: Option<String>,
    skipped: Skipped,
}

/// Read an SVG: `{ project, clipboard, skipped }` as JSON, or an error
/// saying why it could not be read.
#[wasm_bindgen(js_name = importSvg)]
pub fn import_svg(text: &str) -> Result<String, JsError> {
    let imported = read(text)?;
    let output = Output {
        project: imported.project()?,
        clipboard: imported.clipboard()?,
        skipped: imported.skipped,
    };
    Ok(serde_json::to_string(&output)?)
}
