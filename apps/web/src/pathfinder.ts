/**
 * Pathfinder's geometry, in a wasm module of its own
 * (`crates/graphicgene-pathfinder`), fetched the first time it is used: its
 * boolean-operation library would grow the main module by a twelfth. The
 * core hands out the shapes and places the result; this only combines.
 */
import type { Combine, EditorHandle } from "@/editor";

type PathfinderModule = typeof import("./wasm-pathfinder/graphicgene_pathfinder.js");
let loading: Promise<PathfinderModule> | null = null;

function loadPathfinder(): Promise<PathfinderModule> {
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

/**
 * Combine the selected shapes `how`. Resolves to what happened: done, too
 * few shapes, or nothing left. `run` is the editor's, so the change is
 * drawn and recorded like any other.
 */
export async function combineSelection(
  run: <T>(fn: (editor: EditorHandle) => T) => T | undefined,
  how: Combine,
): Promise<"done" | "too-few" | "nothing-left"> {
  const shapes = run((editor) => editor.combineOperands());
  if (!shapes) return "too-few";
  const pathfinder = await loadPathfinder();
  const d = pathfinder.combine(
    shapes.map((s) => s.d),
    new Uint8Array(shapes.map((s) => (s.evenOdd ? 1 : 0))),
    how,
  );
  if (!d) return "nothing-left";
  return run((editor) => editor.placeCombined(how, d)) ? "done" : "nothing-left";
}
