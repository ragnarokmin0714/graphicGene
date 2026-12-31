//! Fonts, and editing text.
//!
//! Text is typed into the platform's own text field — a DOM textarea on the
//! web — because that is where input methods for Chinese, Japanese and the
//! rest live. The shell sends what the field holds on every change, and
//! the canvas draws it through the session's layout; committing records the
//! whole edit as one undo step, as a drag does.

use std::collections::{BTreeMap, BTreeSet};

use crate::color::LinearRgba;
use crate::command::Command;
use crate::doc::StoredFont;
use crate::error::{CoreError, Result};
use crate::geom::{Affine, BezPath, Point, Rect, Shape};
use crate::node::{Node, NodeCommon, NodeId, NodeKind};
use crate::paint::Paint;
use crate::text::{SpanChange, TextNode, TextSpan, TextStyle};

use super::Session;

/// A layer named after its text keeps at most this many characters of it.
const NAME_LENGTH: usize = 40;

/// Text being typed.
#[derive(Debug, Clone)]
pub(super) struct TextEdit {
    id: NodeId,
    /// Made for this edit: in the tree but not the journal until it is
    /// committed with something in it.
    created: bool,
    /// What it said before, and how it was styled.
    original: String,
    original_spans: Vec<TextSpan>,
    /// The characters selected in the text field, `start..end`: what the
    /// panel's size, weight and colour apply to while typing. The caret,
    /// when the two are the same.
    selected: (usize, usize),
    /// The spans before the panel's previews began, to restore between
    /// them, as a property edit restores the nodes.
    span_base: Option<Vec<TextSpan>>,
}

/// A key that moves the caret by lines rather than characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretStep {
    Up,
    Down,
    /// Home.
    LineStart,
    /// End.
    LineEnd,
}

/// The text being typed, for the shell's text field. Document space.
#[derive(Debug, Clone)]
pub struct TextView {
    pub id: NodeId,
    /// The text box's space to the document: where the field goes.
    pub transform: Affine,
    pub content: String,
    pub style: TextStyle,
    /// The text box, in its own space.
    pub bounds: Rect,
    /// The box's fixed width, for the field to wrap at the same place.
    pub wrap: Option<f64>,
    /// Set when the field cannot show the caret where the glyphs are.
    pub marks: Option<TextMarks>,
}

/// The caret and the selection of text a platform's text field cannot set
/// as the core does — along a curve, or in more than one size or weight —
/// for the shell to draw itself. In the text's own space.
#[derive(Debug, Clone)]
pub struct TextMarks {
    /// Its top and its foot, where the selection ends; shown with nothing
    /// selected.
    pub caret: (Point, Point),
    /// The boxes of the characters selected; empty with none.
    pub selection: BezPath,
    /// Where a press means a place in the text.
    pub area: BezPath,
}

impl Session {
    /// Take a font's bytes — TrueType or OpenType. Returns its family.
    pub fn add_font(&mut self, data: Vec<u8>) -> Result<String> {
        self.fonts.add(data)
    }

    /// A font the user brought: kept in the document, so it travels with
    /// it, and set up to draw with. Returns its family; `BadFont` for a file
    /// that is not a TrueType or OpenType font.
    pub fn add_document_font(&mut self, data: Vec<u8>) -> Result<String> {
        let (family, weight) = crate::fonts::describe(&data)?;
        let key = crate::image::key(&data);
        self.fonts.add_once(data.clone())?;
        self.document.insert_font(
            key,
            StoredFont {
                family: family.clone(),
                weight,
                data,
            },
        );
        Ok(family)
    }

    /// Run the selected text along the selected path, as Illustrator's type
    /// on a path does: the path's shape becomes the text's, and the path
    /// itself goes. One undo step; false without one text and one path
    /// selected.
    pub fn put_text_on_path(&mut self) -> Result<bool> {
        self.end_interaction()?;
        let roots = crate::layers::roots(&self.document, self.selection.ids())?;
        let [a, b] = roots[..] else {
            return Ok(false);
        };
        let kind = |id| self.document.get(id).map(|n| &n.kind);
        let (text, path) = match (kind(a)?, kind(b)?) {
            (NodeKind::Text(_), NodeKind::Vector(_)) => (a, b),
            (NodeKind::Vector(_), NodeKind::Text(_)) => (b, a),
            _ => return Ok(false),
        };
        let NodeKind::Vector(vector) = kind(path)? else {
            return Ok(false);
        };
        // The path into the text's own space.
        let to_text =
            self.document.world_transform(text)?.inverse() * self.document.world_transform(path)?;
        let mut curve = vector.path.clone();
        curve.apply_affine(to_text);
        self.execute(Command::Batch(vec![
            Command::SetTextCurve {
                id: text,
                curve: Some(Box::new(curve)),
            },
            Command::Detach { id: path },
        ]))?;
        self.selection.set([text]);
        Ok(true)
    }

    /// Set the selected texts on a path straight again. One undo step.
    pub fn release_text_from_path(&mut self) -> Result<bool> {
        self.end_interaction()?;
        let mut commands = Vec::new();
        for &id in self.selection.ids() {
            if let NodeKind::Text(text) = &self.document.get(id)?.kind
                && text.curve.is_some()
            {
                commands.push(Command::SetTextCurve { id, curve: None });
            }
        }
        if commands.is_empty() {
            return Ok(false);
        }
        self.execute(Command::Batch(commands))?;
        Ok(true)
    }

    /// Turn the selected texts — inside selected groups too — into shapes,
    /// as Illustrator's Create Outlines does: each becomes a group in its
    /// place, with its name and its look, holding a path for every glyph.
    /// Text filled with a gradient becomes one path, since the gradient runs
    /// across all of it. One undo step; false with no text selected that
    /// draws anything.
    pub fn create_outlines(&mut self) -> Result<bool> {
        self.end_interaction()?;
        self.layout()?;
        let mut texts = Vec::new();
        let mut within = crate::layers::roots(&self.document, self.selection.ids())?;
        while let Some(id) = within.pop() {
            match &self.document.get(id)?.kind {
                NodeKind::Text(_) => texts.push(id),
                _ => within.extend_from_slice(self.document.children_of(id)?),
            }
        }
        let mut commands = Vec::new();
        let mut became = BTreeMap::new();
        for id in texts {
            let node = self.document.get(id)?;
            let NodeKind::Text(text) = &node.kind else {
                continue;
            };
            let glyphs = crate::text::glyphs(&self.fonts, text);
            if glyphs.is_empty() {
                continue;
            }
            let characters: Vec<char> = text.content.chars().collect();
            let shape = |name: String, path: BezPath, fill: Option<Paint>| {
                let mut node = Node::vector(name, path, None);
                if let NodeKind::Vector(vector) = &mut node.kind {
                    vector.fill = fill;
                }
                node
            };
            let mut shapes = Vec::new();
            let mut together = BezPath::new();
            for glyph in glyphs {
                if glyph.fill.is_none() && matches!(text.fill, Some(Paint::Gradient(_))) {
                    together.extend(glyph.path);
                } else {
                    let name = characters[glyph.at].to_string();
                    let fill = glyph.fill.or_else(|| text.fill.clone());
                    shapes.push(shape(name, glyph.path, fill));
                }
            }
            if !together.elements().is_empty() {
                let name = layer_name(&text.content);
                shapes.insert(0, shape(name, together, text.fill.clone()));
            }
            let mut group = Node::group("");
            group.common = NodeCommon {
                parent: None,
                ..node.common.clone()
            };
            let parent = node.common.parent.unwrap_or(self.document.root());
            let index = self
                .document
                .children_of(parent)?
                .iter()
                .position(|&c| c == id)
                .unwrap_or(0);
            let group = self.document.insert_detached(group);
            for (i, shape) in shapes.into_iter().enumerate() {
                let shape = self.document.insert_detached(shape);
                self.document.attach(shape, group, i)?;
            }
            commands.push(Command::Detach { id });
            commands.push(Command::Attach {
                id: group,
                parent,
                index,
            });
            became.insert(id, group);
        }
        if commands.is_empty() {
            return Ok(false);
        }
        let selected: Vec<NodeId> = self
            .selection
            .ids()
            .iter()
            .map(|id| *became.get(id).unwrap_or(id))
            .collect();
        self.execute(Command::Batch(commands))?;
        self.selection.set(selected);
        self.hover = None;
        Ok(true)
    }

    /// The families of the document's own fonts, each once.
    pub fn document_families(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for font in self.document.fonts().values() {
            if !out.contains(&font.family) {
                out.push(font.family.clone());
            }
        }
        out
    }

    /// Set up the document's own fonts to draw with: after a load, or a
    /// paste that brought some.
    pub(super) fn sync_document_fonts(&mut self) {
        let files: Vec<Vec<u8>> = self
            .document
            .fonts()
            .values()
            .map(|f| f.data.clone())
            .collect();
        for data in files {
            // Checked when they were added; a file edited by hand that no
            // longer parses is left out, and its text falls back.
            let _ = self.fonts.add_once(data);
        }
    }

    /// Families in the order they arrived; the first sets new text.
    pub fn font_families(&self) -> Vec<String> {
        self.fonts
            .families()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    /// Bumped whenever text is laid out again, which may change what is
    /// missing: check `missing_glyphs` when it moves.
    pub fn glyphs_version(&self) -> u64 {
        self.glyphs_version
    }

    /// Characters the document's text uses that no font at hand has in the
    /// weight they are wanted in, by the family and weight: what the app
    /// layer could fetch.
    pub fn missing_glyphs(&self) -> Result<BTreeMap<(String, u16), BTreeSet<char>>> {
        let mut missing: BTreeMap<(String, u16), BTreeSet<char>> = BTreeMap::new();
        for id in self.document.walk() {
            if let NodeKind::Text(text) = &self.document.get(id)?.kind
                && let Some(layout) = &text.layout
            {
                for &(weight, c) in &layout.missing {
                    missing
                        .entry((text.style.family.clone(), weight))
                        .or_default()
                        .insert(c);
                }
            }
        }
        Ok(missing)
    }

    /// Start typing new text with its box's top-left corner at `point`, in
    /// the first family loaded. The node is drawn as it is typed but joins
    /// the journal only when committed with something in it.
    pub fn begin_text(&mut self, point: Point, fill: LinearRgba) -> Result<NodeId> {
        self.begin_text_box(point, None, fill)
    }

    /// Start typing new text in a box `width` wide, its lines breaking to
    /// fit — or, with `None`, growing with its longest line.
    pub fn begin_text_box(
        &mut self,
        point: Point,
        width: Option<f64>,
        fill: LinearRgba,
    ) -> Result<NodeId> {
        self.end_interaction()?;
        let style = TextStyle {
            family: self
                .fonts
                .families()
                .first()
                .map_or_else(String::new, |f| (*f).to_owned()),
            ..TextStyle::default()
        };
        let mut text = TextNode::new("", style, Some(fill));
        text.width = width;
        let mut node = Node::text("Text", text);
        node.common.transform = Affine::translate(point.to_vec2());
        let root = self.document.root();
        let index = self.document.children_of(root)?.len();
        let id = self.document.insert_detached(node);
        self.document.attach(id, root, index)?;
        self.selection.set([id]);
        self.hover = None;
        self.text_edit = Some(TextEdit {
            id,
            created: true,
            original: String::new(),
            original_spans: Vec::new(),
            selected: (0, 0),
            span_base: None,
        });
        Ok(id)
    }

    /// Start typing into existing text. False for anything else, or text
    /// that is locked.
    pub fn edit_text(&mut self, id: NodeId) -> Result<bool> {
        self.end_interaction()?;
        let node = self.document.get(id)?;
        let NodeKind::Text(text) = &node.kind else {
            return Ok(false);
        };
        if node.common.locked {
            return Ok(false);
        }
        self.text_edit = Some(TextEdit {
            id,
            created: false,
            original: text.content.clone(),
            original_spans: text.spans.clone(),
            selected: {
                let end = text.content.chars().count();
                (end, end)
            },
            span_base: None,
        });
        self.selection.set([id]);
        self.hover = None;
        Ok(true)
    }

    /// What the text field holds now. Drawn, not recorded.
    pub fn preview_text(&mut self, content: &str) -> Result<bool> {
        let Some(edit) = &self.text_edit else {
            return Ok(false);
        };
        let id = edit.id;
        if let NodeKind::Text(text) = &mut self.document.get_mut(id)?.kind {
            text.retext(content);
        }
        Ok(true)
    }

    /// The characters selected in the text field, `start..end`, counted in
    /// characters. While some are, the panel's size, weight and colour
    /// change only them; with none, the whole text.
    pub fn set_text_selection(&mut self, start: usize, end: usize) {
        if let Some(edit) = &mut self.text_edit {
            edit.selected = (start, end.max(start));
        }
    }

    /// The place in the text being typed that a press at `point` means, on
    /// the page: before which character. `None` when nothing is typed.
    pub fn text_index_at(&mut self, point: Point) -> Result<Option<usize>> {
        self.layout()?;
        let Some((id, text)) = self.typed_text()? else {
            return Ok(None);
        };
        let Some(layout) = &text.layout else {
            return Ok(None);
        };
        let at = self.document.world_transform(id)?.inverse() * point;
        Ok(Some(layout.index_at(at, text.curve.is_some())))
    }

    /// Where a caret before character `index` of the text being typed goes
    /// for the up and down keys, Home and End.
    pub fn text_index_from(&mut self, index: usize, step: CaretStep) -> Result<Option<usize>> {
        self.layout()?;
        let Some((_, text)) = self.typed_text()? else {
            return Ok(None);
        };
        Ok(text.layout.as_ref().map(|layout| match step {
            CaretStep::Up => layout.index_beside(index, false),
            CaretStep::Down => layout.index_beside(index, true),
            CaretStep::LineStart => layout.line_edge(index, false),
            CaretStep::LineEnd => layout.line_edge(index, true),
        }))
    }

    /// The text being typed.
    fn typed_text(&self) -> Result<Option<(NodeId, &TextNode)>> {
        let Some(edit) = &self.text_edit else {
            return Ok(None);
        };
        Ok(match &self.document.get(edit.id)?.kind {
            NodeKind::Text(text) => Some((edit.id, text)),
            _ => None,
        })
    }

    /// The selected characters and the text they are in, while typing with
    /// some selected.
    pub(super) fn text_range(&self) -> Option<(NodeId, usize, usize)> {
        let edit = self.text_edit.as_ref()?;
        let (start, end) = edit.selected;
        (start < end).then_some((edit.id, start, end))
    }

    /// Show `change` on the selected characters, in place of the last one
    /// shown. Kept with the typing: committed or cancelled with it.
    pub(super) fn preview_span(&mut self, change: &SpanChange) -> Result<bool> {
        let Some((id, start, end)) = self.text_range() else {
            return Ok(false);
        };
        let NodeKind::Text(text) = &mut self.document.get_mut(id)?.kind else {
            return Ok(false);
        };
        let edit = self.text_edit.as_mut().expect("a range is in an edit");
        let base = edit.span_base.get_or_insert_with(|| text.spans.clone());
        text.spans.clone_from(base);
        text.restyle(start, end, change);
        Ok(true)
    }

    /// Keep what `preview_span` showed. False if it showed nothing.
    pub(super) fn commit_span(&mut self) -> bool {
        self.text_edit
            .as_mut()
            .is_some_and(|edit| edit.span_base.take().is_some())
    }

    /// Put the spans back as they were before `preview_span`.
    pub(super) fn cancel_span(&mut self) -> Result<bool> {
        let Some(edit) = self.text_edit.as_mut() else {
            return Ok(false);
        };
        let Some(base) = edit.span_base.take() else {
            return Ok(false);
        };
        let id = edit.id;
        if let NodeKind::Text(text) = &mut self.document.get_mut(id)?.kind {
            text.spans = base;
        }
        Ok(true)
    }

    /// Record the edit as one undo step. New text left empty goes away, as
    /// does existing text emptied; a layer named after its text follows it.
    /// Returns the node, if it is still there.
    pub fn commit_text(&mut self) -> Result<Option<NodeId>> {
        self.commit_span();
        let Some(edit) = self.text_edit.take() else {
            return Ok(None);
        };
        let id = edit.id;
        let content = self.text_content(id)?;
        let spans = self.text_spans(id)?;
        let blank = content.trim().is_empty();

        if edit.created {
            let (parent, index) = self.document.detach(id)?;
            if blank {
                self.selection.retain_attached(&self.document);
                return Ok(None);
            }
            self.document.get_mut(id)?.common.name = layer_name(&content);
            self.journal
                .execute(&mut self.document, Command::Attach { id, parent, index })?;
            return Ok(Some(id));
        }

        if content == edit.original && spans == edit.original_spans {
            return Ok(Some(id));
        }
        self.set_text_content(id, &edit.original, &edit.original_spans)?;
        if blank {
            self.journal
                .execute(&mut self.document, Command::Detach { id })?;
            self.selection.retain_attached(&self.document);
            return Ok(None);
        }
        let mut commands = vec![Command::SetText {
            id,
            content: content.clone(),
            spans,
        }];
        if self.document.get(id)?.common.name == layer_name(&edit.original) {
            let name = layer_name(&content);
            commands.push(Command::Rename { id, name });
        }
        self.journal
            .execute(&mut self.document, Command::Batch(commands))?;
        Ok(Some(id))
    }

    /// Abandon the edit: new text goes away, existing text says what it
    /// said before.
    pub fn cancel_text(&mut self) -> Result<bool> {
        let Some(edit) = self.text_edit.take() else {
            return Ok(false);
        };
        if edit.created {
            self.document.detach(edit.id)?;
            self.selection.retain_attached(&self.document);
        } else {
            self.set_text_content(edit.id, &edit.original, &edit.original_spans)?;
        }
        Ok(true)
    }

    pub(super) fn text_view(&self) -> Result<Option<TextView>> {
        let Some(edit) = &self.text_edit else {
            return Ok(None);
        };
        let NodeKind::Text(text) = &self.document.get(edit.id)?.kind else {
            return Ok(None);
        };
        // A platform's field sets one straight run in one size and weight.
        let beyond_field = text.curve.is_some()
            || text
                .spans
                .iter()
                .any(|s| s.size.is_some() || s.weight.is_some());
        let marks = text.layout.as_ref().filter(|_| beyond_field).map(|layout| {
            let (start, end) = edit.selected;
            let caret = layout.cells[end.min(layout.cells.len() - 1)];
            TextMarks {
                caret: (caret.top, caret.bottom),
                selection: layout.boxes(start, end),
                area: match text.curve {
                    Some(_) => layout.boxes(0, layout.cells.len()),
                    None => layout.bounds.to_path(0.1),
                },
            }
        });
        Ok(Some(TextView {
            id: edit.id,
            transform: self.document.world_transform(edit.id)?,
            content: text.content.clone(),
            style: text.style.clone(),
            bounds: text.bounds(),
            wrap: text.width.filter(|_| text.curve.is_none()),
            marks,
        }))
    }

    pub(super) fn editing_text(&self) -> bool {
        self.text_edit.is_some()
    }

    fn text_content(&self, id: NodeId) -> Result<String> {
        match &self.document.get(id)?.kind {
            NodeKind::Text(text) => Ok(text.content.clone()),
            _ => Err(CoreError::NotText(id)),
        }
    }

    fn text_spans(&self, id: NodeId) -> Result<Vec<TextSpan>> {
        match &self.document.get(id)?.kind {
            NodeKind::Text(text) => Ok(text.spans.clone()),
            _ => Err(CoreError::NotText(id)),
        }
    }

    fn set_text_content(&mut self, id: NodeId, content: &str, spans: &[TextSpan]) -> Result<()> {
        if let NodeKind::Text(text) = &mut self.document.get_mut(id)?.kind {
            content.clone_into(&mut text.content);
            spans.clone_into(&mut text.spans);
        }
        Ok(())
    }
}

/// A text layer's name: its first line, cut short.
fn layer_name(content: &str) -> String {
    let line = content
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Text")
        .trim();
    let mut name: String = line.chars().take(NAME_LENGTH).collect();
    if line.chars().count() > NAME_LENGTH {
        name.push('…');
    }
    name
}
