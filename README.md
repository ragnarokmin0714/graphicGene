# graphicgene

A vector graphics editor for the web, built on a Rust core compiled to
WebAssembly.

It is designed so that raster editing (Photoshop-like) and UI design
(Figma-like) can be added later without rewriting the core: the document
model, the colour pipeline and the render boundary are already shaped for
them.

**Try it:** <https://ragnarokmin0714.github.io/graphicGene/>

> **Status: v0.12 preview.** The everyday tools of a vector editor are here:
>
> - **Draw** shapes that keep their corners, sides and points editable,
>   bezier paths, freehand lines, and brush strokes with a flat or tapering
>   nib; edit any path point by point, cut it with scissors or a knife,
>   join, offset and combine paths.
> - **Text**, Chinese included: mixed sizes, weights and colours, tracking,
>   boxes that wrap, text on a path, your own fonts, and text as outlines.
> - **Look**: colours and gradients, dashes, blend modes, shadows, blur,
>   clipping masks, placed pictures.
> - **Arrange**: layers and groups, symbols whose copies follow each other,
>   rows and columns that keep themselves tidy, several artboards, align and distribute, smart guides, rulers and a grid.
> - **Files**: autosave in the browser, project files, SVG in and out, and
>   PNG and PDF out.
>
> Everything can be undone, and Illustrator's shortcuts are one setting away.
> The same app also runs in a desktop window on Windows, macOS and Linux,
> saving to files — installers are attached to each release. What comes next
> is in [`ROADMAP.md`](ROADMAP.md).

## Using it

| | |
|---|---|
| `V` `A` `R` `O` `\` `P` `N` `B` `C` `K` `T` `I` `H` | Select, Direct select, Rectangle, Ellipse, Line, Pen, Pencil, Brush, Scissors, Knife, Text, Eyedropper, Hand — `M` and `L` work for Rectangle and Ellipse too; Polygon and Star are in the dock. Single keys work with Chinese input switched on |
| Shape panel | A rectangle's corner radius — one for all four, or each on its own — a polygon's sides, a star's points and inner radius; they stay editable until the shape's points are edited by hand |
| Pencil | Drag to draw freehand; the line is smoothed into a few curves on release, and the pencil stays in hand for the next stroke |
| Brush | Draws like the pencil, with a nib: *Calligraphic* is broad one way and thin the other, *Tapered* comes to a point at one end or both. The Stroke section picks the brush for any path and sets the nib's roundness and angle and the width at each end; the next stroke uses the last brush. SVG and PDF get the stroke as a shape |
| Scissors, Knife | Scissors cut an outline where it is clicked: a closed shape opens there, an open one comes in two. The knife cuts shapes apart along the line drawn across them — the selected ones, or with nothing selected every one it crosses |
| Shortcuts | graphicgene's own, close to Figma's, or Illustrator's — pick in the menu behind the theme button. They differ only where noted below. *Edit shortcuts…* in the same menu changes any command's keys, one by one, kept in this browser |
| `Ctrl/⌘ Shift O` | Text to outlines: shapes to edit point by point, needing no font |
| Text | Click to type, or drag a box whose lines wrap to its width; double-click text or press `Enter` to edit it; `Esc` or a click away to finish. Fonts load as the text needs them. While typing, the panel's size, colour and Bold (`Ctrl/⌘ B`) change only the selected characters. *Auto width* or *Fixed width* in the Text section switches a box between growing and wrapping, and *Tracking* spaces the characters out or in. *Add a font…* in the font menu loads a TTF, OTF or WOFF from disk, kept in the project so it opens the same anywhere |
| Drag with a shape tool | Draw it — `Shift` for equal sides, `Alt` from the centre |
| Snapping | Moving and drawing catch on other layers' and the artboard's edges and centres, and on ruler guides, with a red guide; hold `Ctrl/⌘` to skip it for one drag, `Ctrl/⌘ U` or the zoom menu to turn it off |
| `Shift R` (`Ctrl/⌘ R` in Illustrator's) | Rulers. Drag out of the top ruler for a horizontal guide, out of the left one for a vertical; drag a guide to move it, back onto a ruler to remove it. Guides are saved with the document |
| `Ctrl/⌘ '`, `Ctrl/⌘ Shift '` | Show the grid (every 10 px, stronger every 100); snap moving and drawing to it. Rulers and the grid are your view, not the document's |
| Pen | Click for a corner, drag for a curve; click the first point to close, `Enter` to finish |
| Direct select | Click a shape — inside a group too — to edit its points: drag a point straight away, or the shape by its outline or inside |
| Eyedropper | Click a layer: the selection takes its fill and stroke |
| `D`, `Shift X` | Paint the selection white with a black stroke (text black); swap fill and stroke colours |
| Double-click a path | Edit its points: drag points and handles, click a segment to add a point, double-click a point for corner/curve; `Esc`, `Enter` or a click away from the path to finish |
| Handles on a selection | Scale (`Shift` keeps proportions, `Alt` from the centre; the dragged edge snaps); just outside a corner rotates (`Shift` snaps to 15°) |
| Gradient ends | With one shape filled with a gradient selected, drag its two dots to move where the gradient starts and ends (`Shift`: steps of 45°) |
| `Alt`+drag | Move a copy, leaving the original — with Select or Direct select; `Alt` may go down or up during the drag, what is held at the release decides |
| Arrow keys | Nudge 1px, 10px with `Shift` |
| `Shift O`: Artboard tool | Drag on empty canvas to add an artboard; drag one to move it with the artwork on it, or a handle to resize it, all snapping as layers do; Delete removes it (never the last). The picked artboard — or, with nothing picked, the one you are working on — shows in the panel: its name, width and height, or a preset. `Ctrl/⌘ Alt 0` fits every artboard |
| Artboards, under the layers | Every artboard: click one to pick it, double-click its name to rename it, the button at its end goes to it; `+` adds one, and the right-click menu moves it up or down — the order of a PDF's pages — or deletes it |
| Nothing selected | The properties panel shows the current artboard: type its width and height, or pick a preset |
| Path, in the properties panel | *Offset path* adds a shape that far outside the selected ones, inside when negative; *Outline stroke* turns a stroke into a filled shape; *Join* closes an open path or connects several at their nearest ends (`Ctrl/⌘ J` in Illustrator's shortcuts, `Ctrl/⌘ Shift J` in graphicgene's) |
| `Shift H`, `Shift V` | Flip left to right, top to bottom; also beside the rotation in the panel |
| Pathfinder, in the properties panel | With two shapes or more selected: Unite, Minus front, Intersect, Exclude — as Illustrator's. The result keeps its curves and takes the place and look of the top shape (the back one's for Minus front); groups take part as their shapes. Keys can be given on the shortcuts page |
| Properties panel | The buttons at the top align the selection — several layers with each other, one with the artboard — or space three or more out evenly; the two gap fields show how far apart several are, and put them that far apart when typed. Type a value and press `Enter`; `↑` `↓` step it (`Shift` for 10); drag a field's label sideways to scrub; `Esc` puts back what was being typed or scrubbed |
| Colour swatch | Opens a picker: drag in the square or along the hue and opacity strips, or pick a preset |
| Layers panel | Double-click a name to rename it; the eye and lock on a row hide and lock it; drag rows to reorder, onto the middle of a group to put them inside; right-click for more |
| Right-click on the canvas | Cut, copy, paste, duplicate, delete, group, clipping mask, arrange, select all — on what was right-clicked |
| `Ctrl/⌘ C` `X` `V`, `Ctrl/⌘ D` or `J` | Copy, cut, paste — in place, into this document or another tab's — and duplicate (`Ctrl/⌘ Shift J` in Illustrator's shortcuts). In Illustrator's shortcuts `Ctrl/⌘ D` is Transform Again: the last move once more, copying again after an `Alt`-drag |
| `Ctrl/⌘ F` `B` (Illustrator's) | Paste in front of or behind the selection, in place — what was last copied or pasted here |
| `Ctrl/⌘ G`, `Ctrl/⌘ Shift G` | Group, ungroup |
| `Shift A`: Auto layout | Keeps the selected layers in a row or a column, a set gap apart, in a group of their own. The Auto layout section picks the direction, the gap and how they line up. When one changes size, is hidden or removed, the others move up; drag one past another to change the order |
| `F8`: Create symbol | Makes the selection a symbol. Copy it as often as you like: a change inside any copy — with Direct select, or in the layers panel — shows in all of them when the drag ends. Each keeps its own place, size, opacity and effects. With a layer inside a copy selected, *Only in this copy* lets it keep its text or its colours — a row of buttons with a label each — and take the others' back. The Symbol section selects every copy, or breaks a copy's link so it can go its own way |
| Layers panel menu → Put text on path | With a text and a path selected, the text runs along the path, which goes — Illustrator's type on a path; the text's alignment slides it along. *Release text from path* sets it straight |
| `Ctrl/⌘ 7`, `Ctrl/⌘ Alt 7` | Make a clipping mask — the topmost selected shape clips the rest, as in Illustrator — or release it; also in the layers panel's menu |
| Layer and Effects, in the properties panel | Opacity and a blend mode; a drop shadow (offset, blur, colour) and a layer blur. A translucent or blended group fades and blends as one picture |
| `Ctrl/⌘ ]` `[`, with `Shift` | Bring forward, send backward — with `Shift`, to the front or back |
| `Ctrl/⌘ Shift H`, `Ctrl/⌘ Shift L` | Hide or show, lock or unlock the selection |
| Scroll, `Space`+drag, middle-drag | Pan |
| `Ctrl/⌘`+scroll, pinch | Zoom about the pointer |
| `Ctrl/⌘ +` `−` `0`, `Shift 1` | Zoom in, out, to 100%, to fit the artboard — in Illustrator's shortcuts `Ctrl/⌘ 1` is 100% and `Ctrl/⌘ 0` fits |
| Zoom menu → Outlines | Every shape as a thin line, unfilled — `Ctrl/⌘ Y` in Illustrator's shortcuts |
| `Ctrl/⌘ Z`, `Ctrl/⌘ Shift Z` or `Y` | Undo, redo (`Y` is outlines in Illustrator's shortcuts) |
| `Ctrl/⌘ O`, `Ctrl/⌘ Shift E` | Open a project file or an SVG, export SVG |
| `Ctrl/⌘ Shift P`, or the picture button | Place a picture (PNG, JPEG, or anything the browser shows, kept as PNG) in the middle of the view; pasting a screenshot or dropping a picture file on the window does the same. It moves, scales and turns like any layer, and is saved and exported with the document |
| SVG from other programs | Open it as a document, paste its markup, or drop the file on the window to add it to this one. Shapes, groups, fills, strokes, gradients and embedded PNG and JPEG pictures come in; text, other pictures, clipping paths, masks, filters and patterns are left out for now, and the status bar says which |
| Export menu | SVG; PDF for print — one page the artboard's size, a pixel to a point, text as outlines; or PNG at 1×, 2× or 3×, with or without the white page. Tick *Selection only* to export just the selected layers, cropped to them, or *All artboards* for an SVG or PNG of each. A PDF has a page per artboard |

## How it is built

```
document (arena + change log) → layout pass → RenderScene → Renderer → pixels
          ▲                                     (updated in place;    (only the
    editing session                              reports damage)      damaged rect)
          ▲
   wasm shell, in a browser tab or a desktop window ◄── React UI
```

| Crate | Responsibility |
|---|---|
| `graphicgene-core` | The document, commands and undo, and the editing session — selection, drags, the pen, path editing, and the rules tying them together. Performs no IO and touches no platform API. |
| `graphicgene-render` | The render scene, updated in place from the document's change log; the `Renderer` trait; a CPU backend on `tiny-skia`. |
| `graphicgene-wasm` | A thin shell over the session: ids as strings, results as JSON, pixels read in place from wasm memory. |
| `graphicgene-import` | SVG from other programs, read by `usvg` into a project file or clipboard text. A wasm module of its own, fetched only when an SVG is opened or pasted. |
| `graphicgene-pathfinder` | Boolean operations on curves (`linesweeper`), behind Pathfinder, Offset path and the knife. Likewise a module of its own, fetched on first use. |

The UI (`apps/web`) is React, Tailwind and shadcn, and holds **no** document
state: the document lives in Rust, and React renders a view of it and sends
commands back. The desktop app (`apps/desktop`, Tauri) shows this same web
app in a window; only where files go differs — a file and the system's
dialogs instead of IndexedDB and downloads.

Only what changes is redrawn, and pixels never cross the wasm boundary by
copy. With 500 shapes on the artboard, a frame of dragging one of them costs
about 0.1 ms of work in the core, and panning a 1440×900 view on a 2× screen
about 0.7 ms — a pan shifts the pixels it already has.

[`CLAUDE.md`](CLAUDE.md) records the decisions behind all this — which are
load-bearing, and why — and is worth reading before changing anything
structural.

## Getting started

Requires Rust, [`wasm-pack`](https://rustwasm.github.io/wasm-pack/), Node 24+
and pnpm.

```sh
pnpm install
pnpm dev            # builds the wasm package, then starts Vite
pnpm desktop        # the same, in a desktop window
pnpm build:desktop  # an installer for this system
```

The desktop app builds with [Tauri](https://tauri.app). Windows and macOS
need nothing more; Linux needs the system webview's development libraries
(on Ubuntu: `libwebkit2gtk-4.1-dev build-essential libxdo-dev libssl-dev
libayatana-appindicator3-dev librsvg2-dev`).

## Checks

What CI runs:

```sh
cargo test --workspace                                  # core and renderer
cargo clippy --workspace --all-targets -- -D warnings
pnpm smoke    # the real wasm module end to end, asserting on pixels
pnpm ui       # the React app in jsdom, against the real core
pnpm browser  # the production build in Chromium; ENGINE=firefox for Firefox
pnpm build    # production build
```

`pnpm ui` drives the app with synthetic pointer and keyboard events and even
checks that the canvas matches a full redraw; `pnpm browser` checks what only
an engine can show — typing, focus, layout, files. Its browsers come from
`pnpm --filter @graphicgene/web exec playwright install --only-shell chromium
firefox`. Neither can judge feel or looks: `SHOTS=<folder>` keeps screenshots
to look at. `pnpm bench` prints per-frame costs, to compare before and after
a change to anything drawn every frame.

## Licence

Dual-licensed under MIT or Apache-2.0, at your option.
