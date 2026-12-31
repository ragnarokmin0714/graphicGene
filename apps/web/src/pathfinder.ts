/**
 * Pathfinder's geometry — the knife's and Offset Path's too — in a wasm module of its own
 * (`crates/graphicgene-pathfinder`), fetched the first time it is used: its
 * boolean-operation library would grow the main module by a twelfth. The
 * core hands out the shapes and places the result; this only combines.
 */
import type { Combine, EditorHandle, PathOperand } from "@/editor";

type PathfinderModule = typeof import("./wasm-pathfinder/graphicgene_pathfinder.js");
let loading: Promise<PathfinderModule> | null = null;

export function loadPathfinder(): Promise<PathfinderModule> {
  loading ??= import("./wasm-pathfinder/graphicgene_pathfinder.js").then(async (module) => {
    await module.default();
    return module;
  });
  // A failed fetch is tried again next time rather than remembered.
  loading.catch(() => {
    loading = null;
  });
  return loading;
}

type Run = <T>(fn: (editor: EditorHandle) => T) => T | undefined;

const combine = (pathfinder: PathfinderModule, shapes: PathOperand[], how: Combine) =>
  pathfinder.combine(
    shapes.map((s) => s.d),
    new Uint8Array(shapes.map((s) => (s.evenOdd ? 1 : 0))),
    how,
  );

/**
 * Combine the selected shapes `how`. Resolves to what happened: done, too
 * few shapes, or nothing left. `run` is the editor's, so the change is
 * drawn and recorded like any other.
 */
export async function combineSelection(
  run: Run,
  how: Combine,
): Promise<"done" | "too-few" | "nothing-left"> {
  const shapes = run((editor) => editor.combineOperands());
  if (!shapes) return "too-few";
  const pathfinder = await loadPathfinder();
  const d = combine(pathfinder, shapes, how);
  if (!d) return "nothing-left";
  return run((editor) => editor.placeCombined(how, d)) ? "done" : "nothing-left";
}

/**
 * A path `distance` outside each selected shape — inside, when negative —
 * as a layer of its own.
 */
export async function offsetSelection(run: Run, distance: number): Promise<"done" | "no-shape" | "nothing-left"> {
  const parts = run((editor) => editor.offsetOperands(distance));
  if (!parts?.length) return "no-shape";
  const pathfinder = await loadPathfinder();
  const made = parts
    .map(({ id, how, shapes }) => ({ id, d: combine(pathfinder, shapes, how) }))
    .filter(({ d }) => d);
  return run((editor) => editor.placeOffsets(distance, made)) ? "done" : "nothing-left";
}

/** Make the cut the knife's last stroke asked for. */
export async function cutWithKnife(run: Run): Promise<"done" | "nothing-cut"> {
  const cut = run((editor) => editor.takeKnifeCut());
  if (!cut) return "nothing-cut";
  const pathfinder = await loadPathfinder();
  const pieces = cut.shapes.flatMap(({ id, d, evenOdd }) =>
    pathfinder.divide(d, evenOdd, cut.line).map((piece) => ({ id, d: piece })),
  );
  return run((editor) => editor.placePieces(pieces)) ? "done" : "nothing-cut";
}
