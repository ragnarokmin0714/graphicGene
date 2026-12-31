import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ContextMenu, ContextMenuContent, ContextMenuTrigger } from "@/components/ui/context-menu";
import { resolveBackdrop } from "@/backdrop";
import { Canvas } from "@/Canvas";
import { EYEDROPPER_CURSOR, KNIFE_CURSOR, PEN_CURSOR, SCISSORS_CURSOR } from "@/cursors";
import type {
  EditorHandle,
  Frame,
  GuideAxis,
  HandleLine,
  Keys,
  Overlay,
  PathOverlay,
  PenOverlay,
  Point,
  Rgba,
  TextOverlay,
  Tool,
} from "@/editor";
import { FALLBACK } from "@/fonts";
import { GRADIENT_HANDLE_RADIUS, HANDLE_SIZE, PICK_RADIUS, gradientHandleAt, handleAt, handlesOf } from "@/handles";
import { GRID, GRID_MAJOR, RULER, rulerTicks } from "@/rulers";
import type { ViewPrefs } from "@/useViewPrefs";

type Props = {
  editor: React.RefObject<EditorHandle | null>;
  revision: number;
  run: <T>(fn: (editor: EditorHandle) => T) => T | undefined;
  /** From the core; the cursor depends on it. */
  tool: Tool;
  /** Colour for the next shape or pen path. */
  nextFill: () => Rgba;
  /** Rulers and the grid: the viewer's choice. */
  view: ViewPrefs;
  /** The right-click menu's items; the press picks what it is on first. */
  menu: React.ReactNode;
};

type PointerState = { at: Point } & Keys;

/** The modifiers the core takes from a pointer or key event; ⌘ counts as Ctrl. */
function keysOf(event: { shiftKey: boolean; altKey: boolean; ctrlKey: boolean; metaKey: boolean }): Keys {
  return { shift: event.shiftKey, alt: event.altKey, ctrl: event.ctrlKey || event.metaKey };
}

/** Whether a press went to the core, pans the view — the one thing the page keeps — or moves a ruler guide. */
type DragKind = "core" | "pan" | "guide";

/** The ruler guide under `p`, by its index, if one is within pick distance. */
function guideAt(overlay: Overlay | null, p: Point): { axis: GuideAxis; index: number } | null {
  const rulers = overlay?.rulers ?? [];
  for (let index = rulers.length - 1; index >= 0; index--) {
    const { axis, at } = rulers[index];
    if (Math.abs((axis === "vertical" ? p[0] : p[1]) - at) <= PICK_RADIUS / 2) return { axis, index };
  }
  return null;
}

/** How long panning must pause before shifted pixels are redrawn exactly. */
const SETTLE_DELAY = 150;
/** Ctrl+wheel and pinch zoom: the zoom is multiplied by e^(-deltaY × this). */
const WHEEL_ZOOM = 0.0015;

/** Pointer position in screen pixels: CSS pixels from the viewport's corner. */
function toScreen(element: HTMLElement | null, event: { clientX: number; clientY: number }): Point {
  const rect = element?.getBoundingClientRect();
  return rect ? [event.clientX - rect.left, event.clientY - rect.top] : [0, 0];
}

function isTextField(target: EventTarget | null): boolean {
  return (
    target instanceof Element && !!target.closest("input, textarea, select, [contenteditable]")
  );
}

/**
 * The canvas: the whole area between the chrome, showing the artboard and
 * everything around it through the view. It turns pointer, wheel and key
 * input into core calls, and draws what `overlay()` reports.
 *
 * Everything it hands the core is in screen pixels — pointer positions and
 * pick tolerances alike — and the core maps them through the zoom and pan.
 * All geometry comes back from the core: hit-testing, frames, outlines,
 * anchors, where the artboard is. What a press does is the core's rule too
 * (`pointerDown`); this component pans the view, finds the selection handle
 * under a press — handles are screen-sized — and picks the cursor.
 */
export function Stage({ editor, revision, run, tool, nextFill, view, menu }: Props) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const dragging = useRef<DragKind | null>(null);
  const lastPointer = useRef<PointerState | null>(null);
  const spaceHeld = useRef(false);
  const settleTimer = useRef<number | undefined>(undefined);
  const [cursor, setCursor] = useState("default");
  // Hover only changes the overlay, not the document, so it gets its own
  // tick instead of bumping the document revision.
  const [, setHoverTick] = useState(0);

  const core = editor.current;
  const overlay = core?.overlay() ?? null;
  const mode = overlay?.mode ?? null;

  /** Once panning stops, have shifted pixels redrawn exactly. */
  const scheduleSettle = () => {
    window.clearTimeout(settleTimer.current);
    settleTimer.current = window.setTimeout(() => run((ed) => ed.settle()), SETTLE_DELAY);
  };
  const scheduleSettleRef = useRef(scheduleSettle);
  useEffect(() => {
    scheduleSettleRef.current = scheduleSettle;
  });
  useEffect(() => () => window.clearTimeout(settleTimer.current), []);

  // The viewport's size in device pixels — exact where the browser reports
  // them, so the canvas maps one-to-one onto the screen — and the pixel
  // ratio, which changes when the window moves to another screen. Re-run
  // once the core exists, so a size measured before it loaded is not lost.
  useEffect(() => {
    const element = viewportRef.current;
    if (!element || !core) return;
    const measure = (entry?: ResizeObserverEntry) => {
      const dpr = window.devicePixelRatio || 1;
      const box = entry?.devicePixelContentBoxSize?.[0];
      const rect = entry?.contentRect ?? element.getBoundingClientRect();
      const width = box ? box.inlineSize : Math.round(rect.width * dpr);
      const height = box ? box.blockSize : Math.round(rect.height * dpr);
      if (width > 0 && height > 0) run((ed) => ed.setViewport(width, height, dpr));
    };
    const observer = new ResizeObserver(([entry]) => measure(entry));
    try {
      observer.observe(element, { box: "device-pixel-content-box" });
    } catch {
      observer.observe(element);
    }
    let ratio: MediaQueryList | null = null;
    const onRatio = () => {
      measure();
      watchRatio();
    };
    const watchRatio = () => {
      ratio?.removeEventListener("change", onRatio);
      ratio = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
      ratio.addEventListener("change", onRatio);
    };
    watchRatio();
    return () => {
      observer.disconnect();
      ratio?.removeEventListener("change", onRatio);
    };
  }, [core, run]);

  // The backdrop follows the theme: the core paints it, so it has to be told.
  useEffect(() => {
    if (!core) return;
    const apply = () => {
      const [r, g, b] = resolveBackdrop();
      run((ed) => ed.setBackdrop(r, g, b));
    };
    apply();
    const observer = new MutationObserver(apply);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    return () => observer.disconnect();
  }, [core, run]);

  // Wheel: scroll pans, Ctrl/⌘+wheel and trackpad pinch (which arrives as
  // Ctrl+wheel) zoom about the pointer. Coalesced to one core call per
  // animation frame — a trackpad fires several events per frame, and each
  // zoom is a full redraw. Registered by hand because React's wheel
  // listener is passive and could not stop the page zooming along.
  useEffect(() => {
    const element = viewportRef.current;
    if (!element) return;
    let frame = 0;
    let pan: Point = [0, 0];
    let zoom = 1;
    let anchor: Point = [0, 0];
    const flush = () => {
      frame = 0;
      const [dx, dy] = pan;
      const factor = zoom;
      pan = [0, 0];
      zoom = 1;
      run((ed) => {
        if (dx !== 0 || dy !== 0) ed.panBy(dx, dy);
        if (factor !== 1) ed.zoomBy(factor, anchor[0], anchor[1]);
      });
      if (dx !== 0 || dy !== 0) scheduleSettleRef.current();
    };
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? element.clientHeight : 1;
      if (event.ctrlKey || event.metaKey) {
        zoom *= Math.exp(-event.deltaY * unit * WHEEL_ZOOM);
        anchor = toScreen(element, event);
      } else {
        let [dx, dy] = [event.deltaX * unit, event.deltaY * unit];
        // A plain mouse wheel only scrolls vertically; Shift turns it sideways.
        if (event.shiftKey && dx === 0) [dx, dy] = [dy, 0];
        pan = [pan[0] - dx, pan[1] - dy];
      }
      if (!frame) frame = requestAnimationFrame(flush);
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      element.removeEventListener("wheel", onWheel);
      cancelAnimationFrame(frame);
    };
  }, [run]);

  // Space held: drag to pan, as in every design tool. Not a shortcut — it
  // changes what a drag does — so it does not go through useShortcuts.
  useEffect(() => {
    const onSpace = (event: KeyboardEvent) => {
      if (event.key !== " " || isTextField(event.target)) return;
      // No page scroll, and no "clicking" whatever button has focus.
      event.preventDefault();
      const held = event.type === "keydown";
      if (held === spaceHeld.current) return;
      spaceHeld.current = held;
      if (dragging.current !== "pan") setCursor(held ? "grab" : "default");
    };
    window.addEventListener("keydown", onSpace);
    window.addEventListener("keyup", onSpace);
    return () => {
      window.removeEventListener("keydown", onSpace);
      window.removeEventListener("keyup", onSpace);
    };
  }, []);

  /** Feed a drag position to whatever the press started. */
  const applyDrag = ({ at, ...keys }: PointerState) => {
    run((ed) => ed.pointerMove(at, keys));
  };

  // Pressing or releasing Shift/Alt mid-drag re-applies the constraint
  // without waiting for the pointer to move.
  const applyDragRef = useRef(applyDrag);
  useEffect(() => {
    applyDragRef.current = applyDrag;
  });
  useEffect(() => {
    const onModifier = (event: KeyboardEvent) => {
      const kind = dragging.current;
      const last = lastPointer.current;
      if (!kind || kind === "pan" || !last) return;
      if (!["Shift", "Alt", "Control", "Meta"].includes(event.key)) return;
      // Stops Alt from focusing the browser's menu bar on Windows.
      event.preventDefault();
      lastPointer.current = { at: last.at, ...keysOf(event) };
      applyDragRef.current(lastPointer.current);
    };
    window.addEventListener("keydown", onModifier);
    window.addEventListener("keyup", onModifier);
    return () => {
      window.removeEventListener("keydown", onModifier);
      window.removeEventListener("keyup", onModifier);
    };
  }, []);

  const cursorAt = (p: Point): string => {
    if (spaceHeld.current || tool === "hand") return "grab";
    if (tool === "pen") return PEN_CURSOR;
    if (tool === "eyedropper") return EYEDROPPER_CURSOR;
    if (tool === "scissors") return SCISSORS_CURSOR;
    if (tool === "knife") return KNIFE_CURSOR;
    if (tool === "direct") return "default";
    if (tool === "artboard") return artboardHandle(overlay, p)?.cursor ?? "crosshair";
    if (tool !== "select") return "crosshair";
    if (mode === "path") return "default";
    const target = handleTarget(overlay, p);
    if (target) return target.cursor;
    const guide = guideAt(overlay, p);
    if (guide) return guide.axis === "vertical" ? "ew-resize" : "ns-resize";
    return "default";
  };

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!core) return;
    // The hand tool's presses are panning too: the core never sees them.
    const pans = event.button === 1 || (event.button === 0 && (spaceHeld.current || tool === "hand"));
    if (event.button !== 0 && !pans) return;
    // A drag whose release never arrived — let go outside the window, or
    // its capture lost — is finished as it stands, not undone, before the
    // next one starts.
    if (dragging.current) finishDrag(null);
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // A pointer the browser no longer counts as down: the press goes on
      // without capture, and the window's release still ends it.
    }
    const p = toScreen(viewportRef.current, event);
    const keys = keysOf(event);
    lastPointer.current = { at: p, ...keys };

    if (pans) {
      dragging.current = "pan";
      setCursor("grabbing");
      return;
    }
    // A press on a ruler pulls a new guide out of it.
    const ruler = event.target instanceof Element ? event.target.closest("[data-ruler]") : null;
    if (ruler) {
      dragging.current = "guide";
      const axis = ruler.getAttribute("data-ruler") as GuideAxis;
      run((ed) => ed.beginGuide(axis, null, p));
      setCursor(axis === "vertical" ? "ew-resize" : "ns-resize");
      return;
    }
    const target =
      tool === "select" && mode === null
        ? handleTarget(overlay, p)
        : tool === "artboard"
          ? artboardHandle(overlay, p)
          : null;
    // A guide under the press moves, unless a handle is there first.
    const guide = !target && (tool === "select" || tool === "direct") && mode === null ? guideAt(overlay, p) : null;
    if (guide) {
      dragging.current = "guide";
      run((ed) => ed.beginGuide(guide.axis, guide.index, p));
      return;
    }
    dragging.current = "core";
    run((ed) => ed.pointerDown(p, keys, target, nextFill()));
    if (target) setCursor(target.cursor);
  };

  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const p = toScreen(viewportRef.current, event);
    const kind = dragging.current;
    if (kind === "pan") {
      const last = lastPointer.current?.at ?? p;
      lastPointer.current = { at: p, ...keysOf(event) };
      run((ed) => ed.panBy(p[0] - last[0], p[1] - last[1]));
      scheduleSettle();
      return;
    }
    if (kind) {
      lastPointer.current = { at: p, ...keysOf(event) };
      applyDrag(lastPointer.current);
      return;
    }
    if (!core) return;
    // Unpressed, a move only changes the overlay — a hover outline, the
    // pen's preview — so it gets its own tick, not a document revision.
    if (core.pointerMove(p, keysOf(event))) setHoverTick((t) => t + 1);
    setCursor(cursorAt(p));
  };

  /**
   * End the drag in progress, keeping what it did: at `at` (screen), or
   * where it last was when the release itself never came.
   */
  const finishDrag = (at: Point | null) => {
    const kind = dragging.current;
    if (!kind) return;
    dragging.current = null;
    if (kind === "core") run((ed) => ed.pointerUp());
    if (kind === "guide") {
      // Dropped back on a ruler, the guide goes.
      const drop = at ?? lastPointer.current?.at ?? null;
      const onRuler = !!drop && view.rulers && (drop[0] < RULER || drop[1] < RULER);
      run((ed) => ed.endGuide(onRuler));
    }
  };

  const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    const at = toScreen(viewportRef.current, event);
    finishDrag(at);
    setCursor(cursorAt(at));
  };

  // A drag the system takes over — a touch turned into a pan, a pen
  // leaving range — is abandoned: what it meant is not known.
  const onPointerCancel = () => {
    const kind = dragging.current;
    if (!kind) return;
    dragging.current = null;
    if (kind === "core" || kind === "guide") run((ed) => ed.pointerCancel());
  };

  // A capture lost mid-drag is not the user changing their mind: the drag
  // keeps where it got to, as a release there would. (Losing it after the
  // release, as every drag does, finds nothing left to end.) Undoing it
  // instead was what put shapes back where they started.
  const onLostCapture = () => finishDrag(null);

  const onPointerLeave = () => {
    if (!dragging.current && core?.clearHover()) setHoverTick((t) => t + 1);
  };

  // What a double-click means — edit a path's points, toggle one — is the
  // core's rule; only a double-click while panning is not one.
  const onDoubleClick = (event: React.MouseEvent) => {
    if (spaceHeld.current) return;
    const p = toScreen(viewportRef.current, event);
    run((ed) => ed.doubleClick(p));
  };

  return (
    <ContextMenu>
      <ContextMenuTrigger
        asChild
        // Picked before the menu opens, so its items act on what was
        // clicked — or, on empty canvas, on nothing: paste, select all.
        onContextMenu={(event) => {
          if (dragging.current) return;
          const p = toScreen(viewportRef.current, event);
          run((ed) => ed.selectUnder(p));
        }}
      >
    <div
      ref={viewportRef}
      data-viewport
      data-view={core ? `${core.zoom} ${core.pan[0]} ${core.pan[1]}` : undefined}
      className="absolute inset-0 touch-none overflow-hidden"
      style={{ cursor }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerCancel}
      onLostPointerCapture={onLostCapture}
      onPointerLeave={onPointerLeave}
      onDoubleClick={onDoubleClick}
      onMouseDown={(event) => {
        // The middle button's default is autoscroll; here it pans. And a
        // press that opens text to type, now or on release (a text box
        // being drawn), must keep the text field focused: the browser's
        // own default for a press on the canvas, which comes after ours,
        // would move focus away from it, and the typing would go nowhere.
        const typing = editor.current?.mode === "text" || editor.current?.tool === "text";
        if (event.button === 1 || (event.button === 0 && typing)) {
          event.preventDefault();
        }
      }}
    >
      <Canvas editor={editor} revision={revision} />
      {overlay &&
        view.grid &&
        core &&
        overlay.artboards.map((board) => <Grid key={board.id} artboard={board.rect} zoom={core.zoom} />)}
      {overlay && <OverlayLayer overlay={overlay} />}
      {view.rulers && core && (
        <Rulers zoom={core.zoom} pan={core.pan} width={core.width} height={core.height} />
      )}
      {overlay?.text && <TextField key={overlay.text.id} text={overlay.text} run={run} />}
    </div>
      </ContextMenuTrigger>
      <ContextMenuContent className="min-w-52">{menu}</ContextMenuContent>
    </ContextMenu>
  );
}

/** Characters before UTF-16 place `at`, and the other way round: the core counts characters, a field UTF-16 units. */
const characters = (value: string, at: number) => Array.from(value.slice(0, at)).length;
const utf16 = (value: string, index: number) => Array.from(value).slice(0, index).join("").length;

/** The keys that move a caret by lines, which only the core knows once it draws the caret. */
const LINE_KEYS: Record<string, "up" | "down" | "home" | "end"> = {
  ArrowUp: "up",
  ArrowDown: "down",
  Home: "home",
  End: "end",
};

/** The word around UTF-16 place `at` in `value`, as the browser divides the language. */
function wordAt(value: string, at: number): [number, number] {
  for (const { segment, index } of new Intl.Segmenter(undefined, { granularity: "word" }).segment(value)) {
    if (at < index + segment.length) return [index, index + segment.length];
  }
  return [value.length, value.length];
}

/** The paragraph around UTF-16 place `at`. */
function paragraphAt(value: string, at: number): [number, number] {
  const end = value.indexOf("\n", at);
  return [value.lastIndexOf("\n", at - 1) + 1, end < 0 ? value.length : end];
}

/**
 * Where text is typed: a browser text field over the text box, because that
 * is where input methods for Chinese and every other language live.
 *
 * The field shows only the caret and the selection — its own text is
 * transparent. What you see is the core's layout, drawn on the canvas from
 * what the field holds, sent on every change; the field is set in the same
 * font, size and line height so its caret sits where the core draws. It
 * does not scroll, and has room to spare on the side the text grows
 * towards, so a keystroke never shifts it before the core catches up.
 *
 * Text along a curve, or in mixed sizes, no field can set. Then the core
 * says where the caret and the selection are (`text.marks`) and this draws
 * them, with the field — still where the typing goes — shrunk to nothing at
 * the caret, where an input method opens its window. Presses and the keys
 * that move by lines ask the core for the place they mean.
 */
function TextField({ text, run }: { text: TextOverlay; run: Props["run"] }) {
  const field = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const element = field.current;
    if (!element) return;
    element.focus();
    element.setSelectionRange(element.value.length, element.value.length);
    // Once more after the press that opened it is over, should anything
    // in the meantime have taken focus away.
    const again = requestAnimationFrame(() => {
      if (document.activeElement !== element) element.focus();
    });
    return () => cancelAnimationFrame(again);
  }, []);
  const { marks } = text;
  useLayoutEffect(() => {
    const element = field.current;
    // Shrunk to the caret, the field scrolls to keep its own there.
    if (element && !marks) element.scrollLeft = element.scrollTop = 0;
  });
  // What is selected is what the panel's size, weight and colour change.
  // Listened for natively, on everything that can move it: React's
  // onSelect is pieced together from other events. The field counts UTF-16
  // units; the core, characters.
  const reported = useRef("");
  const report = useCallback(() => {
    const element = field.current;
    if (!element) return;
    const { value, selectionStart, selectionEnd } = element;
    const [start, end] = [characters(value, selectionStart), characters(value, selectionEnd)];
    if (reported.current === `${start} ${end}`) return;
    reported.current = `${start} ${end}`;
    run((ed) => ed.setTextSelection(start, end));
  }, [run]);
  useEffect(() => {
    const element = field.current;
    if (!element) return;
    const events = ["select", "selectionchange", "keyup", "pointerup", "input"];
    for (const type of events) element.addEventListener(type, report);
    return () => {
      for (const type of events) element.removeEventListener(type, report);
    };
  }, [report]);

  /** Select from `anchor` to `head`, UTF-16 places, the caret at `head`. */
  const select = (anchor: number, head: number) => {
    field.current?.setSelectionRange(
      Math.min(anchor, head),
      Math.max(anchor, head),
      head < anchor ? "backward" : "forward",
    );
    // The event for it comes later; the caret should not.
    report();
  };
  /** The end of the selection that stays put, and the one that moves. */
  const ends = (element: HTMLTextAreaElement): [number, number] =>
    element.selectionDirection === "backward"
      ? [element.selectionEnd, element.selectionStart]
      : [element.selectionStart, element.selectionEnd];
  /** The UTF-16 place a press means, by the core's layout. */
  const placeOf = (event: React.MouseEvent<SVGElement>): number | null => {
    const p = toScreen(event.currentTarget.closest<HTMLElement>("[data-viewport]"), event);
    const index = run((ed) => ed.textIndexAt(p));
    const value = field.current?.value;
    return index == null || value === undefined ? null : utf16(value, index);
  };
  /** Where the press being dragged began. */
  const pressed = useRef<number | null>(null);

  const line = text.size * text.lineHeight;
  // A fixed-width box wraps where the core wraps: no room to spare beside it.
  const slack = text.wrap === null ? text.size * 2 : 0;
  const shift = text.align === "left" ? 0 : text.align === "center" ? -slack / 2 : -slack;
  const place: React.CSSProperties = marks
    ? {
        left: marks.caret[0],
        top: Math.min(marks.caret[1], marks.caret[3]),
        width: 2,
        height: Math.max(1, Math.hypot(marks.caret[2] - marks.caret[0], marks.caret[3] - marks.caret[1])),
        opacity: 0,
        pointerEvents: "none",
        whiteSpace: "pre",
      }
    : {
        width: (text.wrap ?? text.width) + slack,
        height: text.height + line,
        transform: `matrix(${text.matrix.join(",")}) translateX(${shift}px)`,
        transformOrigin: "0 0",
      };
  return (
    <>
    <textarea
      ref={field}
      aria-label="Text"
      defaultValue={text.content}
      spellCheck={false}
      autoComplete="off"
      className={`caret-primary selection:bg-primary/25 absolute top-0 left-0 m-0 resize-none overflow-hidden border-0 bg-transparent p-0 text-transparent outline-none ${text.wrap === null ? "whitespace-pre" : "whitespace-pre-wrap break-words"}`}
      // Geometry from the core, so inline: the text box's place on screen.
      style={{
        ...place,
        fontFamily: `"${text.family}", "${FALLBACK}"`,
        fontSize: text.size,
        lineHeight: `${line}px`,
        textAlign: text.align,
        // After every character, the last too, as the core adds it.
        letterSpacing: text.tracking ? `${text.tracking / 1000}em` : undefined,
        fontKerning: "normal",
        // The core draws no ligatures, so the field's caret must not expect them.
        fontVariantLigatures: "none",
      }}
      // Presses in the field place the caret; they are not canvas presses,
      // and its right-click menu is the browser's, with spelling and paste.
      onPointerDown={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onInput={(event) => {
        const content = event.currentTarget.value;
        run((ed) => ed.previewText(content));
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          run((ed) => ed.escape());
        }
        const step = LINE_KEYS[event.key];
        if (marks && step && !event.nativeEvent.isComposing && !(event.ctrlKey || event.metaKey || event.altKey)) {
          event.preventDefault();
          const element = event.currentTarget;
          const [anchor, head] = ends(element);
          const to = run((ed) => ed.textIndexFrom(characters(element.value, head), step));
          if (to == null) return;
          const at = utf16(element.value, to);
          select(event.shiftKey ? anchor : at, at);
        }
        // Bold, as in every editor: the selection's, or the whole text's.
        if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "b") {
          event.preventDefault();
          run((ed) => {
            const bold = ed.properties()?.text?.weight === 700;
            ed.setProperty({ fontWeight: bold ? 400 : 700 });
          });
        }
      }}
    />
    {marks && (
      <svg className="pointer-events-none absolute inset-0 overflow-visible" width="100%" height="100%" aria-hidden="true">
        <path
          data-testid="text-area"
          d={marks.area}
          fill="transparent"
          style={{ pointerEvents: "all", cursor: "text" }}
          onPointerDown={(event) => {
            event.stopPropagation();
            if (event.button !== 0) return;
            try {
              event.currentTarget.setPointerCapture(event.pointerId);
            } catch {
              // Already up: a click, with nothing to follow.
            }
          }}
          onMouseDown={(event) => {
            event.stopPropagation();
            // The field keeps the focus, so the typing goes on.
            event.preventDefault();
            const element = field.current;
            const at = placeOf(event);
            if (event.button !== 0 || !element || at === null) return;
            pressed.current = null;
            if (event.detail === 2) select(...wordAt(element.value, at));
            else if (event.detail > 2) select(...paragraphAt(element.value, at));
            else {
              pressed.current = event.shiftKey ? ends(element)[0] : at;
              select(pressed.current, at);
            }
          }}
          onPointerMove={(event) => {
            if (pressed.current === null) return;
            const at = placeOf(event);
            if (at !== null) select(pressed.current, at);
          }}
          onPointerUp={() => {
            pressed.current = null;
          }}
          onPointerCancel={() => {
            pressed.current = null;
          }}
          onDoubleClick={(event) => event.stopPropagation()}
        />
        <path data-testid="text-selection" d={marks.selection} className="fill-primary/25" />
        {!marks.selection && (
          <line
            // A new place starts the blink over, lit.
            key={marks.caret.join(" ")}
            data-testid="caret"
            x1={marks.caret[0]}
            y1={marks.caret[1]}
            x2={marks.caret[2]}
            y2={marks.caret[3]}
            strokeWidth={1.5}
            className="stroke-primary animate-caret"
          />
        )}
      </svg>
    )}
    </>
  );
}

/**
 * Everything drawn over the artwork, in screen pixels. Positions come
 * straight from the core's overlay, so they are inline attributes and
 * styles, never Tailwind classes; the classes here only pick colours.
 */
/** The handle under `p`: a gradient end first, then the frame's. */
function handleTarget(overlay: Overlay | null, p: Point) {
  if (!overlay || overlay.locked) return null;
  return gradientHandleAt(overlay.gradient, p) ?? (overlay.frame ? handleAt(overlay.frame, p) : null);
}

/** The handle of the picked artboard under `p`; one resizes it, and it does not turn. */
function artboardHandle(overlay: Overlay | null, p: Point) {
  const target = overlay?.frame && overlay.artboards.some((b) => b.selected) ? handleAt(overlay.frame, p) : null;
  return target?.kind === "scale" ? target : null;
}

function OverlayLayer({ overlay }: { overlay: Overlay }) {
  const { frame, outlines, hover, marquee } = overlay;
  return (
    <>
      {overlay.artboards.map((board) => (
        <ArtboardChrome key={board.id} artboard={board} />
      ))}
      <svg
        className="pointer-events-none absolute inset-0 overflow-visible"
        width="100%"
        height="100%"
        aria-hidden="true"
      >
        {hover && <path d={hover} fill="none" strokeWidth={1.5} className="stroke-primary" />}
        {/* One selected node is outlined by its frame; several get their own
            outlines so it is clear what the shared frame contains. */}
        {outlines.length > 1 &&
          outlines.map((d, i) => (
            <path key={i} d={d} fill="none" strokeWidth={1} className="stroke-primary/70" />
          ))}
        {/* A locked selection shows where it is, dashed and without
            handles: the canvas cannot move it. */}
        {frame && (
          <polygon
            points={frame.corners.map((c) => c.join(",")).join(" ")}
            fill="none"
            strokeWidth={1}
            strokeDasharray={overlay.locked ? "4 3" : undefined}
            className="stroke-primary"
          />
        )}
        {frame &&
          !overlay.locked &&
          handlesOf(frame).map((handle) => (
            <rect
              key={`${handle.u},${handle.v}`}
              x={handle.at[0] - HANDLE_SIZE / 2}
              y={handle.at[1] - HANDLE_SIZE / 2}
              width={HANDLE_SIZE}
              height={HANDLE_SIZE}
              rx={1.5}
              strokeWidth={1}
              className="stroke-primary fill-white"
            />
          ))}
        {marquee && (
          <rect
            x={marquee[0]}
            y={marquee[1]}
            width={marquee[2] - marquee[0]}
            height={marquee[3] - marquee[1]}
            strokeWidth={1}
            className="fill-primary/8 stroke-primary"
          />
        )}
        {overlay.knife && (
          <path data-testid="knife" d={overlay.knife} fill="none" strokeWidth={1.5} className="stroke-rose-500" />
        )}
        {overlay.guides.map(([x0, y0, x1, y1], i) => (
          <line key={i} x1={x0} y1={y0} x2={x1} y2={y1} strokeWidth={1} className="stroke-rose-500" />
        ))}
        {overlay.rulers.map(({ axis, at }, i) =>
          axis === "vertical" ? (
            <line key={i} data-guide={axis} x1={at} y1={0} x2={at} y2="100%" strokeWidth={1} className="stroke-cyan-500" />
          ) : (
            <line key={i} data-guide={axis} x1={0} y1={at} x2="100%" y2={at} strokeWidth={1} className="stroke-cyan-500" />
          ),
        )}
        {overlay.gradient && <GradientHandles gradient={overlay.gradient} />}
        {overlay.pen && <PenLayer pen={overlay.pen} />}
        {overlay.path && <PathLayer path={overlay.path} />}
      </svg>
      {frame && <SizeLabel frame={frame} />}
    </>
  );
}

/**
 * An artboard's name and size above its top-left corner, and the shadow
 * that lifts it off the backdrop; the one picked with the artboard tool is
 * outlined. The page itself is painted by the core.
 */
function ArtboardChrome({ artboard }: { artboard: Overlay["artboards"][number] }) {
  const [x0, y0, x1, y1] = artboard.rect;
  return (
    <>
      <div
        data-artboard={artboard.name}
        className={`shadow-float pointer-events-none absolute ring-1 ${artboard.selected ? "ring-primary ring-2" : "ring-black/5"}`}
        style={{ left: x0, top: y0, width: x1 - x0, height: y1 - y0 }}
      />
      <div
        className={`text-label pointer-events-none absolute flex justify-between gap-3 whitespace-nowrap ${artboard.current ? "text-foreground" : "text-muted-foreground"}`}
        style={{ left: x0, top: y0 - 18, minWidth: x1 - x0 }}
      >
        <span className="truncate font-medium">{artboard.name}</span>
        <span className="tabular-nums">
          {Math.round(artboard.width * 100) / 100} × {Math.round(artboard.height * 100) / 100}
        </span>
      </div>
    </>
  );
}

/**
 * The grid over the artboard, drawn by the browser as two repeating
 * gradients: thin lines every `GRID` units, stronger ones every
 * `GRID × GRID_MAJOR`. The fine lines go when they would crowd together.
 */
function Grid({ artboard, zoom }: { artboard: Overlay["artboard"]["rect"]; zoom: number }) {
  const [x0, y0, x1, y1] = artboard;
  const minor = GRID * zoom;
  const major = minor * GRID_MAJOR;
  const lines = (size: number, color: string) =>
    [
      `linear-gradient(to right, ${color} 1px, transparent 1px) 0 0 / ${size}px ${size}px`,
      `linear-gradient(to bottom, ${color} 1px, transparent 1px) 0 0 / ${size}px ${size}px`,
    ].join(", ");
  const layers = [lines(major, "var(--grid-major)")];
  if (minor >= 6) layers.push(lines(minor, "var(--grid-minor)"));
  return (
    <div
      data-testid="grid"
      className="pointer-events-none absolute"
      style={{ left: x0, top: y0, width: x1 - x0, height: y1 - y0, background: layers.join(", ") }}
    />
  );
}

/**
 * Rulers along the top and the left, in document units through the view.
 * A press on one pulls a guide out of it (see `onPointerDown`); a guide
 * dropped back on either goes.
 */
function Rulers({ zoom, pan, width, height }: { zoom: number; pan: Point; width: number; height: number }) {
  const label = (value: number) => (Number.isInteger(value) ? value : value.toFixed(1)).toString();
  return (
    <>
      <svg
        data-ruler="horizontal"
        aria-label="Horizontal ruler"
        className="bg-card text-muted-foreground absolute top-0 border-b"
        style={{ left: RULER, height: RULER, width: Math.max(0, width - RULER) }}
      >
        {rulerTicks(zoom, pan[0] - RULER, width - RULER).map((t) => (
          <g key={t.value}>
            <line x1={t.at} x2={t.at} y1={t.major ? 0 : RULER - 5} y2={RULER} stroke="currentColor" strokeWidth={1} />
            {t.major && (
              <text x={t.at + 3} y={10} fontSize={9} fill="currentColor">
                {label(t.value)}
              </text>
            )}
          </g>
        ))}
      </svg>
      <svg
        data-ruler="vertical"
        aria-label="Vertical ruler"
        className="bg-card text-muted-foreground absolute left-0 border-r"
        style={{ top: RULER, width: RULER, height: Math.max(0, height - RULER) }}
      >
        {rulerTicks(zoom, pan[1] - RULER, height - RULER).map((t) => (
          <g key={t.value}>
            <line y1={t.at} y2={t.at} x1={t.major ? 0 : RULER - 5} x2={RULER} stroke="currentColor" strokeWidth={1} />
            {t.major && (
              <text x={10} y={t.at + 3} fontSize={9} fill="currentColor" transform={`rotate(-90 10 ${t.at + 3})`}>
                {label(t.value)}
              </text>
            )}
          </g>
        ))}
      </svg>
      <div className="bg-card absolute top-0 left-0 border-r border-b" style={{ width: RULER, height: RULER }} />
    </>
  );
}

/** A gradient's ends joined by a line: the start filled, the end hollow. */
function GradientHandles({ gradient }: { gradient: NonNullable<Overlay["gradient"]> }) {
  const { start, end } = gradient;
  return (
    <g data-testid="gradient-handles">
      <line x1={start[0]} y1={start[1]} x2={end[0]} y2={end[1]} strokeWidth={1} className="stroke-primary" />
      <circle
        cx={start[0]}
        cy={start[1]}
        r={GRADIENT_HANDLE_RADIUS}
        strokeWidth={1.5}
        className="fill-primary stroke-white"
      />
      <circle
        cx={end[0]}
        cy={end[1]}
        r={GRADIENT_HANDLE_RADIUS}
        strokeWidth={1.5}
        className="fill-white stroke-primary"
      />
    </g>
  );
}

/** Anchor squares and handle dots, sized in screen px like frame handles. */
const ANCHOR_SIZE = 7;
const HANDLE_DOT = 3.5;

function PenLayer({ pen }: { pen: PenOverlay }) {
  const [first] = pen.anchors;
  return (
    <>
      {pen.preview && (
        <path d={pen.preview} fill="none" strokeWidth={1} className="stroke-primary" />
      )}
      <HandleLines handles={pen.handles} />
      {pen.anchors.map((at, i) => (
        <AnchorMark key={i} at={at} selected={i === pen.anchors.length - 1} />
      ))}
      {/* The ring that says "click here to close". */}
      {pen.closable && first && (
        <circle cx={first[0]} cy={first[1]} r={7} fill="none" strokeWidth={1.5} className="stroke-primary" />
      )}
    </>
  );
}

function PathLayer({ path }: { path: PathOverlay }) {
  return (
    <>
      <path d={path.outline} fill="none" strokeWidth={1} className="stroke-primary" />
      <HandleLines handles={path.handles} />
      {path.anchors.map((anchor, i) => (
        <AnchorMark key={i} at={anchor.at} selected={anchor.selected} />
      ))}
    </>
  );
}

function HandleLines({ handles }: { handles: HandleLine[] }) {
  return handles.map(([ax, ay, hx, hy], i) => (
    <g key={i}>
      <line x1={ax} y1={ay} x2={hx} y2={hy} strokeWidth={1} className="stroke-primary/70" />
      <circle cx={hx} cy={hy} r={HANDLE_DOT} strokeWidth={1} className="stroke-primary fill-white" />
    </g>
  ));
}

function AnchorMark({ at, selected }: { at: Point; selected: boolean }) {
  return (
    <rect
      x={at[0] - ANCHOR_SIZE / 2}
      y={at[1] - ANCHOR_SIZE / 2}
      width={ANCHOR_SIZE}
      height={ANCHOR_SIZE}
      strokeWidth={1}
      data-selected={selected || undefined}
      className="stroke-primary data-selected:fill-primary fill-white"
    />
  );
}

/** "W × H" under the frame, as in Figma — in document units, whatever the zoom. */
function SizeLabel({ frame }: { frame: Frame }) {
  const bottom = Math.max(...frame.corners.map((c) => c[1]));
  const centerX = frame.corners.reduce((sum, c) => sum + c[0], 0) / 4;
  const round = (n: number) => Math.round(n * 10) / 10;
  return (
    <div
      className="bg-primary text-primary-foreground text-label pointer-events-none absolute rounded px-1.5 py-0.5 font-medium whitespace-nowrap tabular-nums"
      style={{ left: centerX, top: bottom + 8, transform: "translateX(-50%)" }}
    >
      {round(frame.width)} × {round(frame.height)}
    </div>
  );
}
