/**
 * SVG from other programs, read by a wasm module of its own
 * (`crates/graphicgene-import`). It is fetched the first time an SVG is
 * opened or pasted, not at start-up: its SVG reader would grow the main
 * module by a third, for something most visits never do.
 *
 * It answers in formats the core already reads — a project file to open,
 * clipboard text to paste — so nothing past this file knows it exists.
 */

/** What the SVG had that a document cannot hold yet, by kind; left out. */
export type Skipped = {
  text: number;
  images: number;
  clipPaths: number;
  masks: number;
  filters: number;
  patterns: number;
};

export type ImportedSvg = {
  project: string;
  /** null when nothing in it could be read. */
  clipboard: string | null;
  skipped: Skipped;
};

type ImportModule = typeof import("./wasm-import/graphicgene_import.js");
let loading: Promise<ImportModule> | null = null;

function loadImporter(): Promise<ImportModule> {
  loading ??= import("./wasm-import/graphicgene_import.js").then(async (module) => {
    await module.default();
    return module;
  });
  // A failed fetch is tried again next time rather than remembered.
  loading.catch(() => {
    loading = null;
  });
  return loading;
}

/** Read an SVG; rejects with the reason when it is not one this can read. */
export async function importSvg(text: string): Promise<ImportedSvg> {
  const importer = await loadImporter();
  return JSON.parse(importer.importSvg(text)) as ImportedSvg;
}

/** Whether text is worth handing to `importSvg`: an `<svg` tag near the start. */
export function looksLikeSvg(text: string): boolean {
  return /<svg[\s>]/i.test(text.slice(0, 4096));
}

const KINDS: [keyof Skipped, string, string][] = [
  ["text", "text", "texts"],
  ["images", "image", "images"],
  ["clipPaths", "clipping path", "clipping paths"],
  ["masks", "mask", "masks"],
  ["filters", "filter", "filters"],
  ["patterns", "pattern", "patterns"],
];

/** "Left out: 2 texts, 1 filter", or null when everything came in. */
export function skippedNote(skipped: Skipped): string | null {
  const parts = KINDS.filter(([key]) => skipped[key] > 0).map(
    ([key, one, many]) => `${skipped[key]} ${skipped[key] === 1 ? one : many}`,
  );
  return parts.length ? `Left out: ${parts.join(", ")}` : null;
}
