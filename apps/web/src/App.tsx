import { X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { TooltipProvider } from "@/components/ui/tooltip";
import { SWATCHES } from "@/color";
import type { EditorMode, Tool } from "@/editor";
import { encodePng } from "@/files";
import { fontFile, loadBaseFonts, loadMissingFonts, showDocumentFonts } from "@/fonts";
import { ArtboardList, type BoardRow } from "@/ArtboardList";
import { Header } from "@/Header";
import { type LayerActions, LayerPanel } from "@/LayerPanel";
import { detectPlatform, type OpenedFile, type Platform } from "@/platform";
import { type ArrangeActions, type PropertyActions, PropertiesPanel } from "@/PropertiesPanel";
import { MOD, type Shortcut, useShortcuts, withOverrides } from "@/shortcuts";
import { KeyLabelsProvider, labelsOf, MenuKey } from "@/keys";
import {
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
} from "@/components/ui/context-menu";
import { ShortcutsDialog } from "@/ShortcutsDialog";
import { useShortcutOverrides } from "@/useShortcutOverrides";
import { Stage } from "@/Stage";
import { StatusBar, type ViewActions } from "@/StatusBar";
import { importSvg, looksLikeSvg, skippedNote } from "@/svgImport";
import { combineSelection, cutWithKnife, loadPathfinder, offsetSelection } from "@/pathfinder";
import { isPicture, loadMissingImages, pictureName, readPicture } from "@/images";
import { ToolDock } from "@/ToolDock";
import { useEditor } from "@/useEditor";
import { useKeymap } from "@/useKeymap";
import { GRID } from "@/rulers";
import { useViewPrefs } from "@/useViewPrefs";

/**
 * The artboard for a brand-new document. After that the size belongs to the
 * document — a loaded file brings its own — so it is read back from the core.
 */
const NEW_ARTBOARD = { id: "", name: "Artboard 1", width: 800, height: 600 };
const PROJECT_FILE = "graphicgene-project.json";
const SVG_FILE = "graphicgene.svg";
const PNG_FILE = "graphicgene.png";
const PDF_FILE = "graphicgene.pdf";
/** Quiet time after the last edit before autosaving, in ms. */
const AUTOSAVE_DELAY = 800;
/** Arrow-key nudge, and with Shift held, in document units. */
const NUDGE = 1;
const NUDGE_LARGE = 10;

const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

/** Status-bar guidance for tools and modes whose controls are not visible. */
function hintFor(tool: Tool, mode: EditorMode | null): string | null {
  if (mode === "pen") {
    return `Click the first point to close · Enter or Esc to finish · ${MOD}+Z removes the last point`;
  }
  if (mode === "path") {
    return "Drag points and handles · Click a segment to add a point · Double-click a point for corner/curve · Enter, Esc or a click away to finish";
  }
  if (mode === "text") return "Type · Esc or click outside to finish";
  switch (tool) {
    case "pen":
      return "Click to add a point · Drag to pull out a curve";
    case "rect":
    case "ellipse":
      return "Drag to draw · Shift for equal sides · Alt from the centre";
    case "text":
      return "Click to add text · Drag a box for text that wraps · Click text to type into it";
    case "artboard":
      return "Drag on empty canvas to draw an artboard · Drag one to move it, with the artwork on it · Delete removes it";
    case "direct":
      return "Click a shape to edit its points, inside groups too · Drag a point, or the shape";
    case "scissors":
      return "Click an outline to cut it there";
    case "knife":
      return "Draw across shapes to cut them apart · Alt for a straight cut · Shift for 45° · With a selection, only that is cut";
    case "eyedropper":
      return "Click a layer: the selection takes its fill and stroke";
    case "hand":
      return "Drag to pan";
    default:
      return null;
  }
}

/**
 * The app shell. Every handler sends a command into the core and re-reads
 * what came back; nothing here mirrors document state. Selection lives in the core
 * as well, because it drives transforms.
 *
 * What React does keep is view state: the active tool, and `notice`, a
 * status-bar message about the last save or load.
 *
 * Persistence is app-layer IO: the core hands over JSON, and this component
 * autosaves it after each pause in editing, restores it on the next visit,
 * and moves project files and exports in and out. Where they go is the
 * platform's business (`platform.ts`): IndexedDB and downloads in a
 * browser, files and the system's dialogs in the desktop app.
 */
export function App() {
  const { editor, revision, error, clearError, run, ready } = useEditor(
    NEW_ARTBOARD.width,
    NEW_ARTBOARD.height,
  );
  const [notice, setNotice] = useState<string | null>(null);
  const { keymap, setKeymap } = useKeymap();
  /** Null until known; nothing is read or written before then. */
  const [platform, setPlatform] = useState<Platform | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const pictureInput = useRef<HTMLInputElement>(null);
  const fontInput = useRef<HTMLInputElement>(null);
  /**
   * Autosave stays off until the stored project has been read back — or
   * for good, if it could not be loaded, so an empty document never
   * overwrites a project this build failed to open.
   */
  const restored = useRef(false);
  const lastSaved = useRef<string | null>(null);

  const core = editor.current;
  const artboard = core?.artboard ?? NEW_ARTBOARD;
  const zoom = core?.zoom ?? 1;
  // Rows are re-read only when the core says they may have changed — never
  // during a drag, which is when this component re-renders every frame.
  const layersVersion = core?.layersVersion ?? null;
  const layers = useMemo(
    () => (core && layersVersion !== null ? core.layers() : []),
    [core, layersVersion],
  );
  const layerCount = layers.length;
  const selectionCount = core?.selectionCount ?? 0;
  const mode = core?.mode ?? null;
  // The tool is session state in the core, like the selection: a finished
  // shape hands back to Select there, not here.
  const tool: Tool = core?.tool ?? "select";
  // Read every render, since a canvas drag changes it every frame; the
  // object stays the same while nothing in it changes, so the panel is
  // memoised on it.
  const properties = core?.properties() ?? null;
  const nextFill = () => SWATCHES[layerCount % SWATCHES.length];

  const layerActions: LayerActions = useMemo(
    () => ({
      select: (id, additive) => run((editor) => editor.selectLayer(id, additive)),
      rename: (id, name) => run((editor) => editor.rename(id, name)),
      setVisible: (id, visible) => run((editor) => editor.setVisible(id, visible)),
      setLocked: (id, locked) => run((editor) => editor.setLocked(id, locked)),
      move: (target, place) => run((editor) => editor.moveSelection(target, place)),
      arrange: (how) => run((editor) => editor.arrange(how)),
      group: () => run((editor) => editor.group()),
      ungroup: () => run((editor) => editor.ungroup()),
      makeMask: () => {
        if (run((editor) => editor.makeClippingMask()) === false) {
          setNotice("A clipping mask needs a shape on top of what it clips");
        }
      },
      releaseMask: () => run((editor) => editor.releaseClippingMask()),
      createSymbol: () => {
        const made = run((editor) => editor.createSymbol());
        if (made === false) setNotice("Select layers that are not a symbol yet");
        if (made) setNotice("Made a symbol: copy it, and a change inside any copy shows in all of them");
      },
      breakSymbol: () => run((editor) => editor.breakSymbolLink()),
      textOnPath: () => {
        if (run((editor) => editor.putTextOnPath()) === false) {
          setNotice("Select one text and one path to put it on");
        }
      },
      releaseText: () => run((editor) => editor.releaseTextFromPath()),
      outlineText: () => {
        if (run((editor) => editor.createOutlines()) === false) setNotice("Select text to turn into shapes");
      },
      toggleVisible: () => run((editor) => editor.toggleVisible()),
      toggleLocked: () => run((editor) => editor.toggleLocked()),
      remove: () => run((editor) => editor.deleteSelection()),
      duplicate: () => run((editor) => editor.duplicate()),
    }),
    [run],
  );

  // Copy, cut and paste arrive as the browser's clipboard events, the one
  // place a page may use the system clipboard without asking. A text field
  // keeps its own; everything else is the document's. The last nodes seen
  // going through are kept for Paste in Front and Back, which are keys, not
  // clipboard events, and so cannot read the system clipboard.
  const lastClip = useRef<string | null>(null);
  useEffect(() => {
    const inTextField = (target: EventTarget | null) =>
      target instanceof Element && !!target.closest("input, textarea, select, [contenteditable]");
    const onCopy = (event: ClipboardEvent) => {
      if (inTextField(event.target) || !event.clipboardData) return;
      const text = run((editor) => (event.type === "cut" ? editor.cut() : editor.copy()));
      if (!text) return;
      lastClip.current = text;
      event.clipboardData.setData("text/plain", text);
      event.preventDefault();
    };
    const onPaste = (event: ClipboardEvent) => {
      if (inTextField(event.target)) return;
      const text = event.clipboardData?.getData("text/plain");
      if (text && run((editor) => editor.paste(text))) {
        lastClip.current = text;
        event.preventDefault();
        return;
      }
      // A screenshot, or a picture copied from another program.
      const picture = [...(event.clipboardData?.files ?? [])].find(isPicture);
      if (picture) {
        event.preventDefault();
        void placePicture(picture, "Pasted the picture");
        return;
      }
      // Other programs copy artwork as SVG markup, as text or typed as SVG.
      const svg = event.clipboardData?.getData("image/svg+xml") || text;
      if (svg && looksLikeSvg(svg)) {
        event.preventDefault();
        void pasteSvg(svg);
      }
    };
    document.addEventListener("copy", onCopy);
    document.addEventListener("cut", onCopy);
    document.addEventListener("paste", onPaste);
    return () => {
      document.removeEventListener("copy", onCopy);
      document.removeEventListener("cut", onCopy);
      document.removeEventListener("paste", onPaste);
    };
  }, [run]);

  const propertyActions: PropertyActions = useMemo(
    () => ({
      onPreview: (change) => run((editor) => editor.previewProperty(change)),
      onCommit: () => run((editor) => editor.commitProperty()),
      onCancel: () => run((editor) => editor.cancelProperty()),
      onSet: (change) => run((editor) => editor.setProperty(change)),
    }),
    [run],
  );

  const onArtboard = useCallback(
    (width: number, height: number) => run((editor) => editor.setArtboard(width, height)),
    [run],
  );

  const arrangeActions: ArrangeActions = useMemo(
    () => ({
      onAlign: (how) => run((editor) => editor.align(how)),
      onDistribute: (axis) => run((editor) => editor.distribute(axis)),
      onCombine: (how) => {
        void combineSelection(run, how)
          .then((outcome) => {
            if (outcome === "too-few") setNotice("Pathfinder needs two shapes or more; text and pictures cannot take part");
            if (outcome === "nothing-left") setNotice("Nothing would be left: the shapes do not overlap");
          })
          .catch(() => setNotice("Pathfinder could not be loaded"));
      },
      onSelectInstances: () => run((editor) => editor.selectInstances()),
      onBreakSymbol: () => run((editor) => editor.breakSymbolLink()),
      onStack: (how) => run((editor) => editor.setStack(how)),
      onOwn: (what, on) => run((editor) => editor.setOwn(what, on)),
      onFlip: (axis) => run((editor) => editor.flip(axis)),
      onOffset: (distance) => {
        void offsetSelection(run, distance)
          .then((outcome) => {
            if (outcome === "no-shape") setNotice("Select a shape to offset, and a distance other than 0");
            if (outcome === "nothing-left") setNotice("Nothing fits that far inside");
          })
          .catch(() => setNotice("Offset Path could not be loaded"));
      },
      onOutlineStroke: () => {
        if (run((editor) => editor.outlineStrokes()) === false) setNotice("Select a shape with a stroke to outline");
      },
      onJoin: () => {
        if (run((editor) => editor.joinPaths()) === false) setNotice("Join takes one open path to close, or several to connect");
      },
    }),
    [run],
  );

  // By content: the panel it sits in is not rebuilt while nothing in it changes.
  const boardRows = JSON.stringify(
    core?.artboards().map(({ id, name, rect: [x0, y0, x1, y1] }) => ({ id, name, width: x1 - x0, height: y1 - y0 })) ?? [],
  );
  const boardPicked = core?.artboardPicked ?? false;
  const artboardList = useMemo(
    () => (
      <ArtboardList
        artboards={JSON.parse(boardRows) as BoardRow[]}
        current={artboard.id}
        picked={boardPicked}
        actions={{
          select: (id) => run((editor) => editor.selectArtboard(id)),
          show: (id) =>
            run((editor) => {
              editor.selectArtboard(id);
              editor.zoomToFit();
            }),
          add: () =>
            run((editor) => {
              editor.addArtboard();
              editor.zoomToFitAll();
            }),
          rename: (id, name) => run((editor) => editor.rename(id, name)),
          move: (id, index) => run((editor) => editor.moveArtboard(id, index)),
          remove: (id) =>
            run((editor) => {
              editor.selectArtboard(id);
              editor.deleteSelection();
            }),
        }}
      />
    ),
    [boardRows, artboard.id, boardPicked, run],
  );

  const undo = () => run((editor) => editor.undo());
  const redo = () => run((editor) => editor.redo());

  useEffect(() => {
    let live = true;
    detectPlatform()
      .then((found) => live && setPlatform(found))
      .catch(() => live && setNotice("Could not start the app's file storage"));
    return () => {
      live = false;
    };
  }, []);

  /** Write the autosave unless unchanged; `force` reports even then. */
  const save = async (force = false) => {
    const core = editor.current;
    if (!core || !platform || !restored.current || core.busy) return;
    const json = core.toJson();
    if (json === lastSaved.current && !force) return;
    try {
      await platform.writeProject(json);
      lastSaved.current = json;
      setNotice(`Saved ${timeFormat.format(new Date())}`);
    } catch {
      setNotice(platform.desktop ? "Could not write the autosave file" : "Could not save in this browser");
    }
  };

  // Fonts: each family's Latin slice once the core is up, then whatever
  // characters the core could not set, each time it lays text out. This
  // runs after the canvas has drawn — child effects first — so it sees the
  // layout that drawing just did.
  useEffect(() => {
    if (!ready || !editor.current) return;
    void loadBaseFonts(editor.current).then(() => run(() => {}));
  }, [ready, run, editor]);
  const glyphsSeen = useRef(0);
  useEffect(() => {
    const core = editor.current;
    if (!core || core.glyphsVersion === glyphsSeen.current) return;
    glyphsSeen.current = core.glyphsVersion;
    void loadMissingFonts(core).then((added) => added && run(() => {}));
  });
  // The document's own fonts go to the browser too, for the text field.
  useEffect(() => {
    if (editor.current) showDocumentFonts(editor.current);
  });
  const documentFamilies = [...new Set((core?.documentFonts() ?? []).map((f) => f.family))];

  /** A font file from disk into the document, and onto the selected text. */
  async function addFont(file: File) {
    try {
      const sfnt = await fontFile(file);
      // Not through `run`, which shows a refusal as an error: a file that
      // is not a font is the user's to hear about, not a fault.
      const family = editor.current?.addDocumentFont(sfnt);
      if (!family) return;
      run((editor) => editor.setProperty({ fontFamily: family }));
      setNotice(`Added the font ${family}`);
    } catch (e) {
      setNotice(`Could not add ${file.name}: ${e instanceof Error ? e.message : "not a font"}`);
    }
  }

  // Pictures arrive as files: after a load or a paste from another
  // document, their pixels are decoded again.
  const imagesSeen = useRef(0);
  useEffect(() => {
    const core = editor.current;
    if (!core || core.imagesVersion === imagesSeen.current) return;
    imagesSeen.current = core.imagesVersion;
    void loadMissingImages(core).then((added) => added && run(() => {}));
  });

  // The knife's cut is made by Pathfinder's module: fetched when the knife
  // is picked up, so that the first cut does not wait for it.
  useEffect(() => {
    if (tool === "knife") loadPathfinder().catch(() => {});
  }, [tool]);
  useEffect(() => {
    if (!editor.current?.knifeWaiting) return;
    cutWithKnife(run)
      .then((outcome) => outcome === "nothing-cut" && setNotice("Nothing there to cut: the knife takes filled or closed shapes, and only selected ones if any are"))
      .catch(() => setNotice("The knife could not be loaded"));
  });

  // Restore the last session once the core is up and the storage is known.
  useEffect(() => {
    if (!ready || !platform) return;
    let cancelled = false;
    platform
      .readProject()
      .then((text) => {
        if (cancelled) return;
        if (text) {
          const loaded = run((editor) => {
            editor.loadJson(text);
            return true;
          });
          if (!loaded) {
            setNotice("Autosave paused: the saved project could not be opened");
            return;
          }
          lastSaved.current = text;
          setNotice("Restored your last session");
        }
        restored.current = true;
      })
      .catch(() => {
        if (!cancelled) {
          setNotice(platform.desktop ? "Autosave paused: the autosave file could not be read" : "Autosave is unavailable in this browser");
        }
      });
    return () => {
      cancelled = true;
    };
  }, [ready, run, platform]);

  // Autosave after each pause in editing. A press in progress is skipped;
  // its release bumps the revision and schedules another try.
  useEffect(() => {
    if (!ready) return;
    const timer = setTimeout(() => void save(), AUTOSAVE_DELAY);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [revision, ready]);

  // Leaving the tab is the last reliable moment to write.
  useEffect(() => {
    const onHide = () => {
      if (document.visibilityState === "hidden") void save();
    };
    document.addEventListener("visibilitychange", onHide);
    return () => document.removeEventListener("visibilitychange", onHide);
  });

  const loadOpened = async ({ name, text }: OpenedFile) => {
    let project = text;
    let note: string | null = null;
    if (/\.svg$/i.test(name) || looksLikeSvg(text)) {
      try {
        const svg = await importSvg(text);
        project = svg.project;
        note = skippedNote(svg.skipped);
      } catch {
        setNotice(`Could not read ${name} as SVG`);
        return;
      }
    }
    const opened = run((editor) => {
      editor.loadJson(project);
      return true;
    });
    if (opened) setNotice(note ? `Opened ${name}. ${note}` : `Opened ${name}`);
  };

  const openFile = async (file: File) => loadOpened({ name: file.name, text: await file.text() });

  /** A picture file placed in the middle of the view, as one undo step. */
  async function placePicture(file: File, done = `Placed ${file.name}`) {
    if (file.type === "image/svg+xml" || /\.svg$/i.test(file.name)) {
      await pasteSvg(await file.text(), file.name);
      return;
    }
    try {
      const picture = await readPicture(file);
      const placed = run((editor) => editor.placeImage(picture.file, picture.size, picture.pixels, pictureName(file)));
      if (placed) setNotice(done);
    } catch {
      setNotice(`Could not place ${file.name}: not a picture this browser can show`);
    }
  }

  /**
   * Cut or copy from a menu: the clipboard events only come with the keys,
   * so the text goes out through the Clipboard API, which a click allows.
   * Kept here as well, for Paste and Paste in Front or Back.
   */
  async function copyOut(cut: boolean) {
    const text = run((editor) => (cut ? editor.cut() : editor.copy()));
    if (!text) return;
    lastClip.current = text;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      setNotice("Copied for pasting here; this browser kept it from the system clipboard");
    }
  }

  /**
   * Paste from a menu: the system clipboard when the browser lets the page
   * read it (it may ask first), else what was last copied here.
   */
  async function pasteIn() {
    let text: string | null = null;
    try {
      text = await navigator.clipboard.readText();
    } catch {
      text = null;
    }
    text ||= lastClip.current;
    if (!text) {
      setNotice("Nothing to paste");
      return;
    }
    const clip = text;
    if (run((editor) => editor.paste(clip))) {
      lastClip.current = clip;
      return;
    }
    if (looksLikeSvg(clip)) await pasteSvg(clip);
    else setNotice("What is on the clipboard is not something to paste here");
  }

  /**
   * SVG markup into the document, on top, as one undo step: pasted, or
   * from a file dropped on the window (`file` names it).
   */
  async function pasteSvg(text: string, file?: string) {
    const what = file ?? "the SVG";
    try {
      const svg = await importSvg(text);
      const clip = svg.clipboard;
      if (!clip || !run((editor) => editor.paste(clip))) {
        setNotice(`Nothing in ${what} could be read`);
        return;
      }
      lastClip.current = clip;
      const done = file ? `Added ${file}` : "Pasted the SVG";
      const note = skippedNote(svg.skipped);
      setNotice(note ? `${done}. ${note}` : done);
    } catch {
      setNotice(`Could not read ${what}`);
    }
  }

  // Files dropped on the window: an SVG goes into the document, a project
  // file opens. Anything else is left to the browser to refuse.
  useEffect(() => {
    const onDragOver = (event: DragEvent) => {
      if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
    };
    const onDrop = (event: DragEvent) => {
      const file = event.dataTransfer?.files[0];
      if (!file) return;
      event.preventDefault();
      if (/\.svg$/i.test(file.name) || file.type === "image/svg+xml") {
        void file.text().then((text) => pasteSvg(text, file.name));
      } else if (isPicture(file)) {
        void placePicture(file);
      } else if (/\.json$/i.test(file.name)) {
        void openFile(file);
      } else {
        setNotice(`${file.name} is not a picture, an SVG or a project file`);
      }
    };
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("drop", onDrop);
    return () => {
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("drop", onDrop);
    };
  });

  /** The desktop's open dialog, or the page's file input in a browser. */
  const open = () => {
    if (!platform?.openProject) {
      fileInput.current?.click();
      return;
    }
    platform
      .openProject()
      .then((file) => file && loadOpened(file))
      .catch(() => setNotice("Could not open the file"));
  };

  /** A download in a browser; the save dialog on the desktop, which reports where it went. */
  const deliver = (name: string, data: string | Blob, type: string) => {
    if (!platform) return;
    platform
      .saveFile(name, data, type)
      .then((saved) => saved && platform.desktop && setNotice(`Saved ${saved}`))
      .catch(() => setNotice(`Could not save ${name}`));
  };

  const downloadProject = () => {
    const json = run((editor) => editor.toJson());
    if (json !== undefined) deliver(PROJECT_FILE, json, "application/json");
  };

  // With `selection`, the selected layers alone, cropped to what they paint.
  const named = (file: string, selection: boolean) => (selection ? file.replace(".", "-selection.") : file);

  /** Which artboards an export of one at a time covers: the current one, or each. */
  const exportBoards = (all: boolean, selection: boolean) =>
    all && !selection ? (core?.artboards() ?? []).map((b) => ({ id: b.id, name: b.name })) : [null];
  /** "graphicgene-Artboard-2.svg": an artboard's name, safe in a file name. */
  const boardFile = (file: string, board: { name: string } | null) =>
    board ? file.replace(".", `-${board.name.trim().replace(/[\s/\\:*?"<>|]+/g, "-")}.`) : file;

  const exportSvg = (selection = false, all = false) => {
    for (const board of exportBoards(all, selection)) {
      const svg = run((editor) => editor.exportSvg(selection, board?.id ?? ""));
      if (svg !== undefined) deliver(boardFile(named(SVG_FILE, selection), board), svg, "image/svg+xml");
    }
  };

  const exportPdf = (selection: boolean) => {
    const pdf = run((editor) => editor.exportPdf(selection));
    if (pdf === undefined) return;
    const blob = new Blob([pdf as Uint8Array<ArrayBuffer>], { type: "application/pdf" });
    deliver(named(PDF_FILE, selection), blob, "application/pdf");
  };

  const exportPng = (scale: number, transparent: boolean, selection: boolean, all = false) => {
    for (const board of exportBoards(all, selection)) {
      const image = run((editor) => editor.exportImage(scale, transparent, selection, board?.id ?? ""));
      if (!image) continue;
      const file = boardFile(named(PNG_FILE, selection), board);
      const filename = scale === 1 ? file : file.replace(".png", `@${scale}x.png`);
      encodePng(image)
        .then((png) => deliver(filename, png, "image/png"))
        .catch(() => setNotice("Could not encode a PNG"));
    }
  };

  /** Switching tools finishes a pen path or point editing in progress. */
  const changeTool = (next: Tool) => run((editor) => editor.setTool(next));

  // What Escape and Enter back out of or finish is the core's rule.
  const escape = () => run((editor) => editor.escape());
  const enter = () => run((editor) => editor.enter());

  const nudge = (dx: number, dy: number) => run((editor) => editor.nudge(dx, dy));
  const arrows: Shortcut[] = (
    [
      ["arrowleft", -1, 0],
      ["arrowright", 1, 0],
      ["arrowup", 0, -1],
      ["arrowdown", 0, 1],
    ] as const
  ).flatMap(([key, x, y]) => [
    { key, repeat: true, run: () => nudge(x * NUDGE, y * NUDGE) },
    { key, shift: true, repeat: true, run: () => nudge(x * NUDGE_LARGE, y * NUDGE_LARGE) },
  ]);

  // The view: per-viewer state that the core keeps, like the selection —
  // and rulers and the grid, which the page keeps between visits.
  const view = useViewPrefs();
  useEffect(() => {
    run((editor) => editor.setGridSnap(view.prefs.gridSnap ? GRID : 0));
  }, [run, view.prefs.gridSnap, ready]);
  const viewActions: ViewActions = {
    zoomIn: () => run((editor) => editor.zoomIn()),
    zoomOut: () => run((editor) => editor.zoomOut()),
    zoomTo100: () => run((editor) => editor.zoomTo(1)),
    zoomToFit: () => run((editor) => editor.zoomToFit()),
    snapping: core?.snapping ?? true,
    toggleSnapping: () => run((editor) => editor.setSnapping(!editor.snapping)),
    outline: core?.outline ?? false,
    toggleOutline: () => run((editor) => editor.setOutline(!editor.outline)),
    rulers: view.prefs.rulers,
    toggleRulers: () => view.toggle("rulers"),
    grid: view.prefs.grid,
    toggleGrid: () => view.toggle("grid"),
    gridSnap: view.prefs.gridSnap,
    toggleGridSnap: () => view.toggle("gridSnap"),
  };

  const shortcuts: Shortcut[] = [
      { id: "tool.select", key: "v", run: () => changeTool("select") },
      { id: "tool.direct", key: "a", run: () => changeTool("direct") },
      { id: "tool.eyedropper", key: "i", run: () => changeTool("eyedropper") },
      { id: "tool.hand", key: "h", run: () => changeTool("hand") },
      { id: "tool.artboard", key: "o", shift: true, run: () => changeTool("artboard") },
      // Illustrator's Fit All in Window.
      { id: "view.fitAll", code: "Digit0", mod: true, alt: true, run: () => run((editor) => editor.zoomToFitAll()) },
      // Figma's letters and Illustrator's for the same tools, free in both
      // sets; tooltips show the first, so the set's own comes first.
      ...(keymap === "illustrator" ? (["ml", "ro"] as const) : (["ro", "ml"] as const)).flatMap(([rect, ellipse]) => [
        { id: "tool.rect", key: rect, run: () => changeTool("rect") },
        { id: "tool.ellipse", key: ellipse, run: () => changeTool("ellipse") },
      ]),
      { id: "tool.pen", key: "p", run: () => changeTool("pen") },
      { id: "tool.pencil", key: "n", run: () => changeTool("pencil") },
      { id: "tool.brush", key: "b", run: () => changeTool("brush") },
      { id: "tool.scissors", key: "c", run: () => changeTool("scissors") },
      { id: "tool.knife", key: "k", run: () => changeTool("knife") },
      { id: "tool.line", key: "\\", code: "Backslash", run: () => changeTool("line") },
      { id: "tool.text", key: "t", run: () => changeTool("text") },
      // Illustrator's paint keys: D for the defaults, Shift+X to swap.
      { id: "edit.defaultPaint", key: "d", run: () => run((editor) => editor.defaultPaint()) },
      { id: "edit.swapPaint", key: "x", shift: true, run: () => run((editor) => editor.swapPaint()) },
      { key: "escape", run: escape },
      { key: "enter", run: enter },
      { id: "edit.delete", key: "delete", run: () => run((editor) => editor.deleteSelection()) },
      { id: "edit.delete", key: "backspace", run: () => run((editor) => editor.deleteSelection()) },
      { id: "edit.selectAll", key: "a", mod: true, run: () => run((editor) => editor.selectAll()) },
      { id: "edit.duplicate", key: "d", mod: true, keymap: "default", run: layerActions.duplicate },
      { id: "edit.repeat", key: "d", mod: true, keymap: "illustrator", run: () => run((editor) => editor.repeatMove()) },
      ...(["front", "back"] as const).map((place) => ({
        id: place === "front" ? "edit.pasteFront" : "edit.pasteBack",
        key: place === "front" ? "f" : "b",
        mod: true,
        keymap: "illustrator" as const,
        run: () => {
          const text = lastClip.current;
          if (text) run((editor) => editor.pasteAt(text, place));
        },
      })),
      // Ctrl+J duplicates in Photoshop and joins in Illustrator; the other is a Shift away.
      { id: "edit.duplicate", key: "j", mod: true, keymap: "default", run: layerActions.duplicate },
      { id: "edit.duplicate", key: "j", mod: true, shift: true, keymap: "illustrator", run: layerActions.duplicate },
      { id: "path.join", key: "j", mod: true, keymap: "illustrator", run: arrangeActions.onJoin },
      { id: "path.join", key: "j", mod: true, shift: true, keymap: "default", run: arrangeActions.onJoin },
      { id: "arrange.flipHorizontal", key: "h", shift: true, run: () => arrangeActions.onFlip("horizontal") },
      { id: "arrange.flipVertical", key: "v", shift: true, run: () => arrangeActions.onFlip("vertical") },
      // Figma's.
      { id: "arrange.stack", key: "a", shift: true, run: () => arrangeActions.onStack("auto") },
      // Illustrator's New Symbol.
      { id: "symbol.create", key: "f8", run: layerActions.createSymbol },
      { id: "text.outlines", key: "o", mod: true, shift: true, run: layerActions.outlineText },
      { id: "arrange.group", key: "g", mod: true, run: layerActions.group },
      { id: "arrange.ungroup", key: "g", mod: true, shift: true, run: layerActions.ungroup },
      // Illustrator's clipping mask keys, by position: Alt changes the character.
      { id: "arrange.mask", code: "Digit7", mod: true, run: layerActions.makeMask },
      { id: "arrange.unmask", code: "Digit7", mod: true, alt: true, run: layerActions.releaseMask },
      // By position, not character: Shift turns "]" into "}" on most layouts.
      { id: "arrange.forward", code: "BracketRight", mod: true, run: () => layerActions.arrange("forward") },
      { id: "arrange.backward", code: "BracketLeft", mod: true, run: () => layerActions.arrange("backward") },
      { id: "arrange.front", code: "BracketRight", mod: true, shift: true, run: () => layerActions.arrange("front") },
      { id: "arrange.back", code: "BracketLeft", mod: true, shift: true, run: () => layerActions.arrange("back") },
      { id: "arrange.visible", key: "h", mod: true, shift: true, run: layerActions.toggleVisible },
      { id: "arrange.locked", key: "l", mod: true, shift: true, run: layerActions.toggleLocked },
      { id: "edit.undo", key: "z", mod: true, run: undo },
      { id: "edit.redo", key: "z", mod: true, shift: true, run: redo },
      { id: "edit.redo", key: "y", mod: true, keymap: "default", run: redo },
      { id: "view.outline", key: "y", mod: true, keymap: "illustrator", run: viewActions.toggleOutline },
      { id: "file.save", key: "s", mod: true, run: () => void save(true) },
      // "=" is where "+" lives unshifted; the numpad's "+" needs no Shift.
      { id: "view.zoomIn", key: "=", mod: true, run: viewActions.zoomIn },
      { id: "view.zoomIn", key: "+", mod: true, run: viewActions.zoomIn },
      { id: "view.zoomIn", key: "+", mod: true, shift: true, run: viewActions.zoomIn },
      { id: "view.zoomOut", key: "-", mod: true, run: viewActions.zoomOut },
      { id: "view.zoom100", key: "0", mod: true, keymap: "default", run: viewActions.zoomTo100 },
      { id: "view.fit", key: "0", mod: true, keymap: "illustrator", run: viewActions.zoomToFit },
      { id: "view.zoom100", key: "1", mod: true, keymap: "illustrator", run: viewActions.zoomTo100 },
      { id: "view.fit", code: "Digit1", shift: true, run: viewActions.zoomToFit },
      // Illustrator's Smart Guides toggle.
      { id: "view.snapping", key: "u", mod: true, run: viewActions.toggleSnapping },
      { id: "view.rulers", key: "r", shift: true, keymap: "default", run: viewActions.toggleRulers },
      { id: "view.rulers", key: "r", mod: true, keymap: "illustrator", run: viewActions.toggleRulers },
      { id: "view.grid", code: "Quote", mod: true, run: viewActions.toggleGrid },
      { id: "view.gridSnap", code: "Quote", mod: true, shift: true, run: viewActions.toggleGridSnap },
      { id: "file.open", key: "o", mod: true, run: open },
      // Illustrator's Place.
      { id: "file.place", key: "p", mod: true, shift: true, run: () => pictureInput.current?.click() },
      { id: "file.exportSvg", key: "e", mod: true, shift: true, run: () => exportSvg() },
      ...arrows,
      // No keys of their own, as in Illustrator: the shortcuts page can give them some.
      ...(["polygon", "star"] as const).map((shape) => ({ id: `tool.${shape}`, run: () => changeTool(shape) })),
      { id: "symbol.break", run: layerActions.breakSymbol },
      { id: "path.outlineStroke", run: arrangeActions.onOutlineStroke },
      ...(["unite", "minusFront", "intersect", "exclude"] as const).map((how) => ({
        id: `path.${how}`,
        run: () => arrangeActions.onCombine(how),
      })),
  ];
  // The viewer's own keys in place of the ones they replaced.
  const { overrides, setOverrides } = useShortcutOverrides();
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const inForce = withOverrides(shortcuts, overrides, keymap);
  useShortcuts(inForce, keymap);
  // By content, so what shows a key re-renders only when a key changes.
  const labels = JSON.stringify(labelsOf(inForce));
  const keyLabels = useMemo(() => JSON.parse(labels) as Record<string, string>, [labels]);

  return (
    <KeyLabelsProvider value={keyLabels}>
    <TooltipProvider delayDuration={400}>
      <div className="flex h-full flex-col">
        <Header
          desktop={platform?.desktop ?? false}
          onOpen={open}
          onPlace={() => pictureInput.current?.click()}
          onDownload={downloadProject}
          onExportSvg={exportSvg}
          onExportPdf={exportPdf}
          hasSelection={selectionCount > 0}
          artboardCount={core?.artboards().length ?? 1}
          onExportPng={exportPng}
          keymap={keymap}
          onKeymap={setKeymap}
          onShortcuts={() => setShortcutsOpen(true)}
        />
        <ShortcutsDialog
          open={shortcutsOpen}
          onOpenChange={setShortcutsOpen}
          keymap={keymap}
          shortcuts={shortcuts}
          overrides={overrides}
          onOverrides={setOverrides}
        />
        <input
          ref={fileInput}
          type="file"
          accept=".json,application/json,.svg,image/svg+xml"
          hidden
          onChange={(event) => {
            const file = event.target.files?.[0];
            // Reset so choosing the same file again still fires.
            event.target.value = "";
            if (file) void openFile(file);
          }}
        />
        <input
          ref={fontInput}
          type="file"
          accept=".ttf,.otf,.woff,font/ttf,font/otf,font/woff"
          aria-label="Font to add"
          hidden
          onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (file) void addFont(file);
          }}
        />
        <input
          ref={pictureInput}
          type="file"
          accept="image/*"
          aria-label="Picture to place"
          hidden
          onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (file) void placePicture(file);
          }}
        />

        {error && (
          <div
            className="bg-destructive/10 text-destructive border-destructive/20 flex items-center gap-2 border-b py-1 pr-1 pl-3"
            role="alert"
          >
            <p className="min-w-0 flex-1 truncate">{error}</p>
            <Button size="icon-xs" onClick={clearError} aria-label="Dismiss">
              <X />
            </Button>
          </div>
        )}

        <main className="flex min-h-0 flex-1">
          <LayerPanel layers={layers} actions={layerActions} footer={artboardList} />
          {/* The backdrop colour shows only until the core's first frame. */}
          <section className="bg-canvas-backdrop relative min-w-0 flex-1">
            <Stage
              editor={editor}
              revision={revision}
              run={run}
              tool={tool}
              nextFill={nextFill}
              view={view.prefs}
              menu={
                <CanvasMenu
                  selected={selectionCount > 0}
                  onCut={() => void copyOut(true)}
                  onCopy={() => void copyOut(false)}
                  onPaste={() => void pasteIn()}
                  layers={layerActions}
                  onSelectAll={() => run((editor) => editor.selectAll())}
                />
              }
            />
            <ToolDock
              tool={tool}
              onToolChange={changeTool}
              onUndo={undo}
              onRedo={redo}
              canUndo={core?.canUndo ?? false}
              canRedo={core?.canRedo ?? false}
            />
          </section>
          <PropertiesPanel
            // A picked artboard shows itself, not the artwork's fields.
            properties={core?.artboardPicked ? null : properties}
            artboard={artboard}
            onArtboard={onArtboard}
            onRenameArtboard={(id, name) => layerActions.rename(id, name)}
            fonts={documentFamilies}
            onAddFont={() => fontInput.current?.click()}
            {...propertyActions}
            {...arrangeActions}
          />
        </main>

        <StatusBar
          artboard={artboard}
          zoom={zoom}
          viewActions={viewActions}
          layerCount={layerCount}
          selectionCount={selectionCount}
          hint={hintFor(tool, mode)}
          notice={notice}
        />
      </div>
    </TooltipProvider>
    </KeyLabelsProvider>
  );
}

/**
 * The canvas's right-click menu: the clipboard and the commands people look
 * for there, each with its key. A right-click picks what it lands on first.
 */
function CanvasMenu({
  selected,
  onCut,
  onCopy,
  onPaste,
  layers,
  onSelectAll,
}: {
  selected: boolean;
  onCut: () => void;
  onCopy: () => void;
  onPaste: () => void;
  layers: LayerActions;
  onSelectAll: () => void;
}) {
  return (
    <>
      <ContextMenuItem disabled={!selected} onSelect={onCut}>
        Cut
        <ContextMenuShortcut>{MOD} X</ContextMenuShortcut>
      </ContextMenuItem>
      <ContextMenuItem disabled={!selected} onSelect={onCopy}>
        Copy
        <ContextMenuShortcut>{MOD} C</ContextMenuShortcut>
      </ContextMenuItem>
      <ContextMenuItem onSelect={onPaste}>
        Paste
        <ContextMenuShortcut>{MOD} V</ContextMenuShortcut>
      </ContextMenuItem>
      <ContextMenuItem disabled={!selected} onSelect={layers.duplicate}>
        Duplicate
        <MenuKey command="edit.duplicate" />
      </ContextMenuItem>
      <ContextMenuItem disabled={!selected} variant="destructive" onSelect={layers.remove}>
        Delete
        <MenuKey command="edit.delete" />
      </ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem disabled={!selected} onSelect={layers.group}>
        Group
        <MenuKey command="arrange.group" />
      </ContextMenuItem>
      <ContextMenuItem disabled={!selected} onSelect={layers.ungroup}>
        Ungroup
        <MenuKey command="arrange.ungroup" />
      </ContextMenuItem>
      <ContextMenuItem disabled={!selected} onSelect={layers.makeMask}>
        Make clipping mask
        <MenuKey command="arrange.mask" />
      </ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem disabled={!selected} onSelect={() => layers.arrange("front")}>
        Bring to front
        <MenuKey command="arrange.front" />
      </ContextMenuItem>
      <ContextMenuItem disabled={!selected} onSelect={() => layers.arrange("back")}>
        Send to back
        <MenuKey command="arrange.back" />
      </ContextMenuItem>
      <ContextMenuSeparator />
      <ContextMenuItem onSelect={onSelectAll}>
        Select all
        <MenuKey command="edit.selectAll" />
      </ContextMenuItem>
    </>
  );
}
