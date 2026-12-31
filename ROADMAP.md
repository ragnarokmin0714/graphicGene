# Roadmap

Milestones are ordered by what unblocks what. Each item says what it needs
and which existing decision it leans on — the point of the architecture is
that most of these are additions, not rewrites.

## v0.1 — the vector core · done, `v0.1.0`

Draw rectangles, ellipses and bezier paths; select, move, scale and rotate
them; edit any path point by point; undo everything; autosave in the browser,
download and reopen project files, export SVG.

Deployed to GitHub Pages. The hands-on browser pass over everything is
scheduled after v0.4.

## v0.2 — a real editing surface · done, `v0.2.0`

The things anyone misses in their first five minutes.

| Item | What it needs |
|---|---|
| ~~Zoom and pan, sharp on HiDPI~~ | **Done 2026-09-28.** `core::view` holds zoom and pan; the canvas covers the stage in device pixels; pans shift pixels and redraw only the new strip, then settle into an exact full redraw; wheel, pinch, Space-drag and middle-drag, zoom shortcuts and a zoom menu. |
| ~~Properties panel~~ | **Done 2026-09-28.** X / Y / W / H, rotation (counter-clockwise, as in Figma), opacity, fill and stroke colour with alpha, stroke width. Fields take typed values, arrow steps and scrubbing on their labels; a colour picker works in HSV over sRGB bytes, which the core converts to its linear model. `core::properties` previews and commits like a canvas drag, so a scrub across fifty values is one undo step and Escape puts it back. |
| ~~Layer panel operations~~ | **Done 2026-09-28.** Rename, show and hide, lock (the canvas cannot move a locked layer; the panel still can), drag to reorder or into a group, bring forward and send backward, group and ungroup. `core::layers` builds each as one batch; a layer that changes parent keeps its place on the page, and ungrouping folds the group's transform and opacity into what it held. |
| ~~Clipboard and duplicate~~ | **Done 2026-09-28.** `core::clipboard` turns the selection into marked, versioned JSON with each tree inline and its place on the page, and pastes it with fresh ids — in place, into this document or another. Duplicate copies each node right above its original. The page moves the text through the browser's copy, cut and paste events. |
| ~~PNG export~~ | **Done 2026-09-28.** `graphicgene_render::export` draws the artboard at 1×, 2× or 3×, with or without the page, as straight-alpha pixels; the browser encodes them (`canvas.toBlob`). A PNG encoder in the wasm cost 53 KB gzipped and nine crates, so tiny-skia is built without it; a native shell can encode with the `png` crate. |
| ~~Tool routing in core~~ | **Done 2026-09-28.** The session holds the tool and takes pointer down / move / up, double-clicks, Escape and Enter, routing each for the tool in hand (`session/tools.rs`). The page keeps panning, the cursor and the screen-space handle hit-test, whose result travels with the press. |

## v0.3 — text · done, `v0.3.0`

Built 2026-09-28. A `Text` node kind and a text tool (`T`): click to type,
double-click or Enter to edit, Escape or a click away to finish — one undo
step. Typing goes through a browser text field over the text box, so
Chinese and every other input method work; the core sets the text and the
canvas draws it as it is typed. Family, size, line height and alignment in
the properties panel; text exports as outlines in SVG and PNG.

The shaping plan changed on measurement: `cosmic-text`'s shaper
(harfrust with skrifa) is 309 KB of gzipped wasm and rustybuzz 232 KB, so
v0.3 shapes simply with `ttf-parser` — cmap, advances, pair kerning — at
41 KB. Fonts are Noto Sans TC and Inter from Fontsource, fetched slice by
slice as the text needs them; the core says what is missing.

## v0.4 — desktop · step 1 done, `v0.4.0`

The test of the architecture, in two steps:

1. ~~**The same web app in a Tauri webview.**~~ **Built 2026-10-05.** Only
   storage changed: the autosave is `autosave.json` in the app's data
   folder, and opening, saving and exporting go through the system's
   dialogs. The rule held — the core did not change; `platform.ts` picks the
   IO, and the desktop half is a chunk the web never fetches. The page's
   file access is four commands of our own (`apps/desktop/src-tauri/src/files.rs`),
   not Tauri's fs plugin, so it writes only where the user picked. The
   Desktop workflow builds Windows, macOS and Linux installers, and drafts
   a release with them on a version tag — from `v0.4.1` on: `v0.4.0`'s
   builds passed on all three systems, but its release step attached the
   bundle folders instead of the files in them. Owed: a look at the real window on
   Windows — this box has no display, and its webview's CSP (wasm, inline
   styles) is checked only by reading it.
2. **The core running natively**, behind Tauri commands, once threads or a
   GPU renderer are worth it. The session API is already shell-agnostic;
   this is a new shell, not a new core. Not started: nothing needs threads
   or a GPU yet.

## v0.5 — editing basics · done, `v0.5.0`

Chosen by Roger on 2026-10-06, after v0.4: what anyone reaches for once
shapes are on the page — like v0.2, many small things rather than one big
one.

| Item | What it needs |
|---|---|
| ~~Align and distribute~~ | **Done 2026-10-06.** `core::align`: line the selection up by an edge or centre — several layers with each other, one with the artboard — or even out the gaps between three or more. Each layer moves by its box on the page, composed through its parent like a drag, and a group moves as one with anything selected inside it. One batch, one undo step. Buttons at the top of the properties panel. |
| ~~Stroke styles~~ | **Done 2026-10-07.** Caps (flat, round, square), joins (sharp, round, bevelled) and dashes (a length and a gap) on `Stroke`, set in the stroke section of the panel. tiny-skia draws them and SVG writes them, each only when not the default, so plain strokes are written as before. The project format is version 3: an older build refuses a file rather than drawing its dashes solid and dropping them on the next save. The renderer's damage reach already allowed for the longest miter (four half-widths), and the randomized redraw test now draws sharp triangles and open zigzags with random caps, joins and dashes to hold it to that. |
| ~~Gradient fills~~ | **Done 2026-10-08.** A fill is a `Paint`: one colour, or a linear or radial gradient of two or more stops, kept in the unit square of the shape's own box so it stretches and turns with the shape — SVG's `objectBoundingBox`, which is how export writes it. A solid fill is written bare, as fills always were, so older files read unchanged. The panel switches a fill between solid, linear and radial (a colour fades out into a gradient; a gradient keeps its first colour when made solid), edits each stop's colour and position, adds a stop in the widest gap in the colour already there (mixed in sRGB, as it is drawn), removes stops down to two, and turns a linear gradient. Owed: handles on the canvas to drag a gradient's ends. |
| ~~Illustrator's shortcuts (issue #3)~~ | **Done 2026-10-08.** A second keymap, Illustrator's, picked beside the theme and kept per viewer; the two differ only on `Ctrl+D` (duplicate / Transform Again), `Ctrl+0` and `Ctrl+1` (100% / fit / 100%), `Ctrl+Y` (redo / outlines) and `Ctrl+F` `Ctrl+B` (paste in front / behind). A single key that an input method or Zhuyin turns into something else is matched by its place on the keyboard, so tools change with Chinese input on. New tools: direct select (`A`: into groups, straight to points, never inserting one where a path was grabbed), eyedropper (`I`), hand (`H`); `M` and `L` for rectangle and ellipse. `D` and `Shift+X` paint the defaults and swap fill and stroke (`core::appearance`, one batch each). `Alt`-drag moves a copy as one undo step; Transform Again repeats the last move, copying again after an `Alt`-drag; outline view is a per-viewer flag on the render scene. Left out: `X` (Illustrator's fill/stroke focus — the panel shows both at once, so there is nothing to switch) and a page to edit shortcuts one by one. Owed: `Alt` pressed mid-drag does not start copying, nor does an `Alt`-drag with direct select; Transform Again repeats moves only, not scales or turns. |
| ~~Snapping and smart guides~~ | **Done 2026-10-08.** `core::snap`: while a drag moves the selection or draws a shape, its left, centre or right — and top, middle or bottom — catch on other visible layers' and the artboard's within the pick distance, and a guide is drawn along each line caught. The lines are gathered when the drag starts; each move only scans them, allocating nothing (`pnpm bench`: dragging one of 500 shapes 0.12 ms, within this box's variance of before). Holding Ctrl (⌘) skips it for that drag, Ctrl+U (Illustrator's Smart Guides key) or the view menu turns it off. An axis Shift locks stays locked. Owed: scale handles do not snap yet. |

## v0.6 — drawing and layout · done, `v0.6.0`

Picked from the candidates gathered on 2026-10-20: v0.5's leftovers, then
the shapes and layout aids every editor has.

**Left over from v0.5**

| Item | What it needs |
|---|---|
| ~~Gradient handles on the canvas~~ | **Done 2026-10-20.** The overlay reports the one selected shape's gradient ends on the page (`GradientHandles`), mapped from the shape's unit box by `gesture::unit_to_page`; the page draws them and hit-tests them before the frame's handles. Dragging one is a gesture like the others — previewed in place, one `SetFill` on release, Escape puts it back; `Shift` keeps it to 45° steps on the page. |
| ~~Scale handles snap~~ | **Done 2026-10-20.** On a frame square to the page, the dragged handle follows the pointer exactly, so the pointer snaps through the same `Snapper` a move uses, on the axes the handle scales. Not with `Shift` (one axis would pull the other) or on a turned frame. |
| ~~`Alt` mid-drag, and with direct select~~ | **Done 2026-10-20.** `Alt` going down during a move swaps to moving copies, going up swaps back (`Session::update_gesture`); what is held at the release decides. Direct select's whole-shape drag copies with `Alt` too. |
| ~~Transform Again for scale and rotate~~ | **Done 2026-10-20.** The last transform is a `gesture::Repeat`: a move's offset, a turn's angle (repeated about the selection's centre), a scale's factors and its fixed point in the frame's unit square. |

**Shapes and drawing**

| Item | What it needs |
|---|---|
| ~~Rounded corners~~ | **Done 2026-10-20.** `VectorNode::primitive` keeps the recipe (`shape.rs`) beside the path; the panel's Shape section sets one radius or each corner's, remaking the path (`SetShape`), and SVG writes `<rect rx>` when all four agree. Hand-editing points drops the recipe. Project format 4. Radii are in the node's own units, so scaling a rectangle by its handles scales its corners too. |
| ~~Polygon, star and line tools~~ | **Done 2026-10-20.** `ShapeKind::{Polygon, Star, Line}`: polygons and stars keep sides, points and inner radius as recipes; a line is stroked, `Shift` keeps it to 45°, `Alt` draws it from the centre. `\` picks the line; polygon and star have no letter, as in Illustrator. |
| ~~Pencil~~ | **Done 2026-10-20.** `N`. The track is thinned by Ramer–Douglas–Peucker and joined by Catmull–Rom curves (`pencil.rs`) into an ordinary path of cubics; a click draws nothing, and the pencil stays in hand. |

**Layout aids and releases**

| Item | What it needs |
|---|---|
| ~~Artboard size~~ | **Done 2026-10-20.** `Command::SetArtboard`, one undo step; with nothing selected the properties panel shows the size, typed or scrubbed, and presets (A4, Letter, HD, social posts, phone, desktop). The whole canvas is redrawn: rare enough not to bother with damage. |
| ~~Rulers and guides~~ | **Done 2026-10-20.** `Shift R` (`Ctrl R` in Illustrator's keys) shows rulers along the top and left, in document units through the view (`rulers.ts`: steps of 1, 2 or 5 × 10ⁿ, at least 60 px between labels). A press on a ruler starts a guide (`Session::begin_guide`); a guide is dragged by itself with Select or Direct select, and dropped back on a ruler it goes — one undo step each. Guides are document state (`Document::guides`, saved), drawn only by the overlay, and `core::snap` catches on them as lines across the whole page, under the same switch as layers. |
| ~~Grid~~ | **Done 2026-10-20.** `Ctrl '` draws a grid over the artboard — every 10 units, stronger every 100, the fine lines dropped below 6 px — as two CSS gradients, costing the canvas nothing. `Ctrl Shift '` snaps moves and new shapes to it (`SnapTo::grid`, the nearest of a grid line and a layer's edge wins). Both, and the rulers, are per viewer in localStorage. |
| ~~Desktop releases published at once~~ | **Done 2026-10-20.** Like reelgene: a tag publishes the installers instead of drafting them, a tag with a `-` as a pre-release; a draft left over is filled in and published. v0.4.1 – v0.5.0 still sit as drafts: publishing them is Roger's click on GitHub (or re-running their Desktop workflow). |

## v0.7 — files and other programs · done, `v0.7.0`

Artwork in from other programs and out for print, built on 2026-10-20.

| Item | What it needs |
|---|---|
| ~~Open and paste SVG~~ | **Done 2026-10-20.** `graphicgene-import`: `usvg` (no default features: no text, fonts, file IO or gzip) reads the SVG; groups with a name or an opacity stay groups, any other is folded into its children's transforms; gradients move into the shape's unit box; a fill on a path with no area is dropped. In the main module `usvg` measured +333 KB raw / ~+130 KB gzipped, so the importer is a wasm module of its own (508 / 224 KB), fetched on first use, answering in a project file (Open, `Ctrl O`) or clipboard text (paste, or a file dropped on the window) — the core gained only a fill rule (format 5). An `href` naming a file is never followed. Left out and counted in the status bar: text (needs `usvg`'s text feature: a font database and a shaper), images, clipping paths, masks, filters, patterns; a radial gradient's focal point; a stroke's gradient (its first colour stands in). |
| ~~Place images~~ | **Done 2026-10-20.** `NodeKind::Image` (`image.rs`): the file kept as it came in the document's store under a hash of its bytes, once however many layers show it, base64 in the project file (format 5) and on the clipboard, written into exported SVG as a data URL; a saved file drops what nothing shows. Decoding is the browser's (`images.ts`: `createImageBitmap`, at most 4096 px on the longer side), the pixels handed to the core premultiplied and drawn by tiny-skia straight from wasm memory, without a copy; until they come a picture is a grey box. `Ctrl Shift P` (Illustrator's Place) or the header button, pasting a screenshot, or dropping a file; other formats the browser shows are kept as PNG. The SVG importer brings in embedded PNG and JPEG too, and embedded SVG as layers. Clipping waits for clipping masks (v0.8). |
| ~~PDF export~~ | **Done 2026-10-20.** `pdf.rs`, hand-written like `svg.rs`, no new dependency: one page the artboard's size, a unit to a point; paths with even-odd, strokes with caps, joins and dashes, opacity and blend modes as graphics states, gradients as axial and radial shadings (stitched functions for three stops or more) clipped to the shape, text as its outlines, JPEG pictures passed through as they are and PNG ones as pixels with a soft mask. Opacity is baked per shape as the renderer does, not as transparency groups. Gradient stops' own transparency and compressed streams, owed here, came with v0.11. The core test prints the file with poppler where it is installed and checks the colours. |
| ~~Export the selection~~ | **Done 2026-10-20.** `clipboard::extract` lifts the selected layers into a document of their own — on the page where they were, with the opacity their groups gave them, pictures and text layout carried along — on an artboard cropped to what they paint (a stroke's outline from kurbo's stroker, so a mitred corner is not cut off); SVG, PDF and PNG then export that unchanged. A *Selection only* tick in the Export menu; files are named `graphicgene-selection.*`. |

## v0.8 — appearance · done, `v0.8.0`

Built on 2026-10-20 on one change to the renderer: layers.

| Item | What it needs |
|---|---|
| ~~Clipping masks~~ | **Done 2026-10-20.** `NodeCommon::clip` on a group: its topmost child — a shape — is not drawn and clips the rest, as in Illustrator (`Ctrl 7`, release `Ctrl Alt 7`, or the layers panel's menu; one undo step, a new group around the selection). Hit-testing and a mask's bounds are its shape's (`Document::clip_child`); the renderer clips the group's layer with a mask of the shape. SVG writes `<clipPath>`, PDF clips, and the SVG importer turns clip paths into masks. |
| ~~Shadows and blur~~ | **Done 2026-10-20.** `Effects` on any layer: one drop shadow (an offset on the page, a blur radius, a colour) and a layer blur, radii as CSS's (twice the standard deviation). The renderer draws the layer into its own buffer, makes the shadow from its alpha, and blurs with three box blurs standing in for a Gaussian; a layer's bounds grow by three deviations plus the offset, so damage covers what moved. SVG writes filters (`feDropShadow`, `feGaussianBlur`, or the chain for both), the importer reads a lone shadow or blur filter back; PDF leaves effects out — they are pixels. |
| ~~Blend modes~~ | **Done 2026-10-20.** The sixteen of CSS, SVG and PDF, by their names, in the Layer section's menu. A shape blends its fill and stroke; a group with a blend mode — or an opacity, a mask or effects — is a layer of its own in the render scene (`RenderLayer`: a run of items drawn into a buffer, then composited once), so a translucent group no longer shows its shapes through each other. Blended in sRGB, as browsers blend `mix-blend-mode`, so exports match; linear blending waits for raster layers. Format 6. |

## v0.9 — text and settings · done, `v0.9.0`

The last of the 2026-10-20 candidates, built the same day.

| Item | What it needs |
|---|---|
| ~~Mixed styles in one text~~ | **Done 2026-10-20.** `TextNode::spans`: sorted, apart, characters `start..end` overriding size, weight or fill — edited as per-character overrides and folded back into spans, so neighbours that agree merge. Typing carries them (`retext`: what is typed takes the style before it); while typing with characters selected — the field reports its selection natively — the panel's size, weight and colour change only them, as part of the typing's one undo step; set for the whole text they replace the spans. Lines grow to their largest size. Weights are real faces: fonts are kept by family and weight (OS/2), the core reports missing glyphs per weight, and the page fetches the bold slices (`fonts.ts`). Coloured spans draw, and export, as a path per colour. Format 7. The caret, which drifted beside a span of another size, is the core's own there since v0.11. |
| ~~Text on a path~~ | **Done 2026-10-20.** `TextNode::curve`, in the text's own space: one line, each glyph centred on its place along the curve's length (kurbo's arc length), turned to its tangent, the baseline on the curve; alignment places the run along it, and what runs off the ends is not drawn. *Put text on path* in the layers panel's menu takes the selected path's shape into the text and removes the path, as Illustrator does; one undo step; *Release* sets it straight. Since v0.11 the caret runs along the curve while typing. |
| ~~Your own fonts~~ | **Done 2026-10-20.** *Add a font…* in the font menu: a TTF, OTF or WOFF (unwrapped in the page; WOFF2 is refused, there being no Brotli in the browser's streams) goes into the document's `fonts`, base64, under a hash of its bytes, and into the session's fonts; loading a project or pasting text set in it sets it up again (`sync_document_fonts`), and a saved file drops fonts no text uses. The page hands them to the browser too, for the text field. |
| ~~A shortcut settings page~~ | **Done 2026-10-20.** *Edit shortcuts…* in the preferences menu: every command with an id (`commands.ts`) and its keys in the keymap in use; a command's button records the next press as its key, taking it from any command that had it, and says so; reset one or all. Kept per viewer and per keymap in localStorage (`useShortcutOverrides`), applied over App's table (`withOverrides`). Escape, Enter and the arrows stay fixed. Tooltips and menus print the keys in use since v0.11. |

## v0.9.1 — first browser feedback · done, `v0.9.1`

Roger's first look at v0.6–v0.9 in a browser, 2026-10-20: text that could
not be started or vanished, drags that sometimes ended back where they
began, and cut and paste he could not find. Neither of the first two
shows in the jsdom checks, which have no browser defaults and no pointer
capture to lose; both now have checks that act as a browser does.

| Item | What it needs |
|---|---|
| ~~Typing that went nowhere~~ | **Done 2026-10-20.** A press that opens text focused the text field from our handler, and then the browser's own default for a press on the canvas moved focus away again — sometimes, by timing. The canvas now keeps that default from running when the press has started typing, and the field takes focus once more after the press, should anything have taken it. |
| ~~Drags that sprang back~~ | **Done 2026-10-20.** Losing pointer capture mid-drag cancelled the drag, putting the shape back; a release that never arrived left the drag open for the next press to cancel. Now a lost capture finishes the drag where it got to, and a press with a drag still open finishes that first. Only `pointercancel`, the system taking over, still abandons one. |
| ~~Cut and paste, where they can be seen~~ | **Done 2026-10-20.** They were keys only. A right-click menu on the canvas, which picks what it lands on, has cut, copy and paste — through the Clipboard API, falling back to what was copied here when the browser will not let the page read the clipboard — and duplicate, delete, group, clipping mask, arrange and select all. |

## v0.10 — everyday editing · done, `v0.10.0`

Chosen on 2026-10-20, while the browser pass of v0.6–v0.9 waits: the gaps
an Illustrator user meets daily. For several artboards Roger accepted the
proposal: artboards as nodes, behaving like Illustrator's for now, so they
can become Figma-style frames later without another format change.

| Item | What it needs |
|---|---|
| ~~Pathfinder~~ | **Done 2026-10-20.** Unite, Minus front, Intersect, Exclude, as Illustrator's, from the properties panel with two shapes or more. `linesweeper` does the geometry on kurbo's curves, so results keep their curves; evaluated against textbook areas (within 0.01%, kurbo's circle being the difference) and 2.7 ms for two 400-curve shapes. Each shape is settled first — open paths closed, even-odd made into plain contours. In the main module it cost 64 KB gzipped, so it is `graphicgene-pathfinder`, a module fetched on first use (115 KB gzipped, `opt-level = "z"`), with the rules in the core's `boolean.rs`. One undo step; the result takes the top shape's look (the back one's for Minus front) and place. |
| ~~Text that wraps~~ | **Done 2026-10-20.** `TextNode::width`: lines break greedily to fit — after spaces, which hang past the edge, and either side of a CJK character, never before closing punctuation such as ，。」; a word wider than the box breaks inside it. Dragging with the text tool draws a box of that width (Illustrator's area type), a click still makes text that grows; the Text section switches between *Auto width* and *Fixed width* and sets the width. The text field wraps at the same width while typing. Format 8. |
| ~~Several artboards~~ | **Done 2026-10-20.** `NodeKind::Artboard` (width, height; placed by a translation), under the document's own artboard root beside the layer tree — so layers, hit-testing, Select All and the layer panel stay about artwork, as Illustrator keeps artboards apart — with ids, undo and saving as any node. A file from before version 9 opens with its page as "Artboard 1"; the last artboard is never deleted. The artboard tool (`Shift O`) draws one on empty canvas, picks one, and moves it with the top-level artwork wholly on it (Illustrator's default). The current artboard — picked, else the one under the selection, else the last picked, else the first — is what the panel's name and size fields, the status bar, `Shift 1` and a one-artboard export mean; `Ctrl Alt 0` fits them all. The renderer draws a page per artboard; snapping and align (one layer to its own artboard) see all of them. SVG and PNG export the current artboard, or each to its own file with *All artboards*; PDF writes a page per artboard. Format 9. The list of artboards and handles to resize them, owed here, came with v0.11. |

## v0.11 — the rest of Illustrator's everyday tools · done, `v0.11.0`

Chosen on 2026-12-31, once `pnpm browser` had taken over most of the
browser pass: the gaps left on the Illustrator list, and what v0.7–v0.10
still owed.

| Item | What it needs |
|---|---|
| ~~Tracking and Create Outlines~~ | **Done 2026-12-31.** Room after each character in thousandths of its size, as Illustrator's, for a text as a whole. *Create outlines* turns text into shapes: one path a colour, one path in all under a gradient. Left out: kerning one pair by hand, and tracking part of a text. |
| ~~The caret where a field cannot show it~~ | **Done 2026-12-31.** The layout reports a cell per character; along a curve or in mixed sizes the page draws the caret and the selection from those, and the browser's field shrinks to the caret, so an input method still opens its window there. |
| ~~Artboards panel and handles~~ | **Done 2026-12-31.** The list under the layers: pick, rename, go to, add, reorder (a PDF's page order), delete. The picked artboard has handles: its size changes, its artwork stays. |
| ~~PDF: compression and fading gradients~~ | **Done 2026-12-31.** A small deflate of our own (`flate.rs`) keeps the core at five dependencies; a gradient's transparency goes into a soft mask over its shading. |
| ~~Cutting, joining, flipping, offsetting~~ | **Done 2026-12-31.** `session/paths.rs`: scissors, the knife, Join, flips, *Offset path* and *Outline stroke*. The knife and the offset use the Pathfinder module in Pathfinder's two steps (the core hands out shapes, the module answers, the core places them), so nothing of it is in the main module. |
| ~~Brushes~~ | **Done 2026-12-31.** `Stroke::brush`: an elliptical nib — roundness and angle — that can grow from one end and shrink to the other; `stroke.rs` works out the shape it passes over, its edges fitted with curves. The path stays editable, and the brush tool is the pencil with the last brush. SVG and PDF get the shape. Left out: art, scatter and pattern brushes, and pen pressure — widths that vary along the path would be `Brush`'s next field. |
| ~~Symbols~~ | **Done 2026-12-31.** `symbols.rs`: an instance is an ordinary group with its symbol's number and contents of its own, so nothing that draws, hits, saves or exports needed to change. After every command the journal brings the other instances in line, in the same undo step. Left out: a panel of symbols with no instance on the page, the sprayer, and following while a drag runs — they follow on its release. |

Format 10 covers tracking, brushes and symbols.

## v0.12 — towards components · done, `v0.12.0`

Built on 2027-01-01, at Roger's word to go on with what quota was left: the
first steps of Figma's half, on v0.11's symbols and the layout pass.

| Item | What it needs |
|---|---|
| ~~Artboards that snap~~ | **Done 2027-01-01.** Drawing, moving and resizing one catch on layers, guides and other artboards. |
| ~~A copy's own text and colours~~ | **Done 2027-01-01.** `NodeCommon::own`: a layer inside an instance keeps its text, or its fill and stroke, for itself — neither sent to the other instances nor taken from them — and takes theirs back when let go. Layers are matched between instances by name and kind (`symbols::matched`), so adding or reordering some does not mix up who keeps what. Format 11. Left out: keeping a size, a picture or whether a layer shows; variants. |
| ~~Typed gaps~~ | **Done 2027-01-01.** Illustrator's Distribute Spacing: the space between each of the selected layers and the next, across and down, shown and set in the panel; the first stays. |
| ~~Auto layout, first form~~ | **Done 2027-01-01.** `GroupNode::stack`: a group keeps its layers in a row or a column, a set gap apart, lined up at either side or by their middles. Where they go is a function of their order, sizes and the setting, worked out by the layout pass (`stacks.rs`) and never journaled, so undo, fonts arriving and a symbol copy's own label need nothing special. Order is the layer panel's; dragging a layer past another changes it. Format 12. Left out: padding and a background that fits (a button growing with its label), layers that stretch to fill, wrapping, and rearranging live while a drag runs. |
| ~~Dragging inside a group~~ | **Done 2027-01-01.** With the select tool a layer already picked inside a group is dragged itself, as in Figma, not its group. |

## Later

| Direction | What it needs |
|---|---|
| GPU renderer | A second `Renderer` (`vello` or `wgpu`). The incremental scene and damage rects already suit a GPU backend. Pin `wgpu`; it breaks its API most releases. |
| Raster layers | A `Raster` node kind, pixel buffers, real blend modes and linear compositing (below). Reachable only because colour is linear `f32` in the model. |
| Components and auto layout | v0.11's symbols are the start: linked groups with contents of their own. Components add variants, and more an instance can keep of its own than v0.12's text and colours. Auto layout has its first form since v0.12; padding with a background that fits its contents comes next, then layers that stretch and wrap. |
| Collaboration | A backend and a conflict model chosen then (a tree CRDT, or a server sequencer). The journal gives undo and replay, not merging. |

## Architectural debt

Known and deliberate, roughly in the order it will start to hurt.

1. **Colour is not composited in linear space yet.** The document stores
   linear `f32` colour, but tiny-skia blends and antialiases in 8-bit sRGB —
   the same gamma-incorrect result browsers produce. Correct blending needs an
   `f32` linear pipeline, from a GPU renderer or an `f32` CPU backend. The
   model already allows it; the renderer does not do it.
2. **Premultiplied pixels reach `ImageData` unconverted.** Correct while every
   pixel is opaque, which holds because every frame starts from the opaque
   backdrop. A transparent backdrop or artboard needs unpremultiplying on the
   way out.
3. **Linear scans.** Hit-testing (after a control-box broad phase) and damage
   computation visit every node. A spatial index (R-tree or BVH) is due once
   documents reach thousands of nodes; no interface assumes the scan.
4. **Structural edits rebuild the whole scene.** Attaching or detaching a
   node, or one appearing or vanishing, redraws everything. They are single
   events, so it is cheap today; very large documents may want in-place
   insertion.
5. **Unbounded undo history.** `SetPath` stores whole paths. Cap or coalesce
   it when memory shows the need.
6. **Per-frame leftovers.** Each refreshed item clones its path (and a
   gradient's stops), the overlay crosses the boundary as JSON, and every
   draw converts its path to tiny-skia's type — and a dashed stroke's
   pattern or a gradient's stops, which tiny-skia takes as `Vec`s. None shows in `pnpm bench` today; measure before
   changing any of them.
7. **Zooming redraws everything.** About 19 ms a frame for a 1440×900
   viewport at 2x with 500 shapes — roughly 50 fps. Showing a scaled copy of
   the last frame while a zoom gesture is under way, or the GPU renderer,
   would remove it.
8. **Anchor ids are positions.** Right for one user — path editing drops its
   point selection when points are added or removed — but collaboration will
   need anchors with stable ids.
9. **Open paths lose their outer end handles.** A `BezPath` has nowhere to
   keep them; it matters once paths can be continued from an end.
10. **Colours are edited in 8-bit sRGB.** The picker and the wasm boundary
    speak sRGB bytes while the document keeps linear floats. Harmless while
    all colour is sRGB; a wide-gamut or HDR colour would be clipped to 8 bits
    the moment it is edited. The boundary would then carry floats, and the
    picker its own colour space.
11. **Text is shaped simply.** No ligatures, and scripts that need real
    shaping — Arabic, Indic, Thai — come out wrong. A full shaper
    (rustybuzz, harfrust) replaces `shape_line`; it costs 200–300 KB of
    gzipped wasm, so it may want loading only when such text appears.
12. **Line breaking is simple.** Greedy, at spaces and around CJK
    characters, with a short list of punctuation that may not start a line
    — no hyphenation, no Unicode line-breaking algorithm. The text field
    wraps by the browser's rules meanwhile, so its caret can stray from the
    core's lines in a corner case.
13. **The text field's caret follows the browser's font metrics.** The
    core uses the font's ascender and descender; a browser on some systems
    uses the OS/2 metrics instead, which can put the caret a pixel or two
    off the glyphs. The glyphs themselves are always the core's, and so is
    the caret where the field cannot follow them (v0.11).
14. **A symbol's instances each hold a copy.** An edit costs one copy of the
    contents per instance, and so does the file. Sharing one set of contents
    would touch everything that walks the tree; it waits for documents where
    the copies show.

## Done in the 2026-09-27 architecture pass

- The editing session moved from the wasm crate into core, so its rules are
  tested in Rust and a desktop shell inherits them.
- Rendering became incremental: the document logs what changed, only that
  area is redrawn, and pixels are read in place from wasm memory. Dragging
  one of 500 shapes went from 9.4 ms to 0.11 ms a frame.
- The artboard size became document state, saved in the project file.
- Hit-testing gained a broad phase (9× faster hovers); the layer panel stopped
  rebuilding on every frame of a drag.
- The React app is now checked in CI, in jsdom, against the real core.
