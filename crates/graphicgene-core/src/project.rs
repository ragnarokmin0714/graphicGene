//! The project file: versioned JSON, backward compatible from v0.1 onward.
//!
//! Core performs no IO — these functions move between a `Document` and bytes,
//! and the app layer decides where those bytes live. IndexedDB is async and
//! `std::fs` is sync; a core that assumed either could not run on the other
//! platform.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::doc::Document;
use crate::error::{CoreError, Result};

/// The version this build writes. It reads every version up to it.
///
/// - 1: v0.1 and v0.2.
/// - 2: text nodes (v0.3). Nothing else changed, so a build that reads 2
///   reads 1 as it always did; a v0.2 build refuses a 2 by its version
///   instead of failing on the text inside.
/// - 3: stroke caps, joins and dashes, and gradient fills (v0.5). The
///   stroke styles are left out of the file when at their defaults, and a
///   solid fill is written as the bare colour every version wrote, so a 2
///   reads as a 3. An older build refuses a 3 rather than misdrawing a
///   gradient or a dash and dropping it on the next save.
/// - 4: shapes keep their recipe beside their path — a rectangle's corner
///   radii, a polygon's sides, a star's points (v0.6). The path is still
///   written, so it draws the same; an older build refuses a 4 rather than
///   edit the path and leave a recipe that no longer describes it. Ruler
///   guides came in the same version, written only when there are any.
/// - 5: a shape's fill rule, written only when it is even-odd, for SVG from
///   other programs, and placed pictures — image layers, and the files
///   they show, base64 in the document's `images` (v0.7). An older build
///   refuses a 5 rather than fill an even-odd shape's holes, or fail on a
///   kind of layer it does not know.
/// - 6: blend modes past the first four, effects — a drop shadow and a
///   layer blur — and clipping masks (v0.8). An older build refuses a 6
///   rather than draw a mask's shape and everything outside it, or drop
///   the effects on the next save.
/// - 7: text in more than one style — spans of another size, weight or
///   colour — and a text's weight, the user's own fonts, kept in the
///   document's `fonts`, and text on a path, its `curve` (v0.9). An older build refuses a 7
///   rather than set it all in one style and drop the spans on saving.
/// - 8: text boxes of a fixed width, their lines wrapping (v0.10). An
///   older build refuses an 8 rather than set such text on one long line
///   and drop the width on saving.
/// - 9: artboards — nodes under the document's own artboard root, any
///   number of them, each placed and sized (v0.10). A file from before is
///   read with its one page as "Artboard 1"; an older build refuses a 9
///   rather than lose every artboard but one.
/// - 10: a text's tracking, strokes drawn with a brush, and symbols —
///   groups numbered as instances of one — each written only when there is
///   some (v0.11). An older build refuses a 10 rather than set such text at
///   another width, draw a brush stroke as a plain line, or edit one
///   instance and leave the others behind.
/// - 11: what a layer inside a symbol's instance keeps of its own, written
///   only when it does (v0.12). An older build refuses an 11 rather than
///   overwrite it the next time the symbol changes.
/// - 12: groups that lay their children out, written only when they do
///   (v0.12). An older build refuses a 12 rather than let them drift apart.
pub const FORMAT_VERSION: u32 = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub document: Document,

    /// Fields written by a newer build than this one.
    ///
    /// Kept so that opening and re-saving a project in an older build does not
    /// silently destroy data it did not understand.
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub unknown: Map<String, Value>,
}

impl Project {
    pub fn new(document: Document) -> Self {
        Self {
            version: FORMAT_VERSION,
            document,
            unknown: Map::new(),
        }
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_json(text: &str) -> Result<Self> {
        // The version is read before anything else, so that a file from a
        // newer build produces a clear error rather than a confusing one.
        let probe: Map<String, Value> = serde_json::from_str(text)?;
        let found = probe.get("version").and_then(Value::as_u64).unwrap_or(0) as u32;
        if found > FORMAT_VERSION {
            return Err(CoreError::UnsupportedVersion {
                found,
                supported: FORMAT_VERSION,
            });
        }
        let mut project: Project = serde_json::from_str(text)?;
        // Before version 9 the page was one size, not artboards.
        project.document.ensure_artboards();
        Ok(project)
    }
}
