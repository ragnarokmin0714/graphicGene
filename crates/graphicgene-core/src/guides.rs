//! Ruler guides: lines across the whole page at one x or one y, dragged out
//! of the rulers, that drawing and moving snap to. They belong to the
//! document — saved, and changed through the journal — but draw nothing:
//! the overlay shows them.

use serde::{Deserialize, Serialize};

/// Which way a guide runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GuideAxis {
    /// Up and down the page, at x = `at`: dragged out of the left ruler.
    Vertical,
    /// Across the page, at y = `at`: dragged out of the top ruler.
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Guideline {
    pub axis: GuideAxis,
    pub at: f64,
}

/// Guides land on tenths of a unit: numbers people can read back.
pub fn round(at: f64) -> f64 {
    (at * 10.0).round() / 10.0
}
