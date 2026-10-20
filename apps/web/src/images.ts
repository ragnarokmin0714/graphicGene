/**
 * Placed pictures, decoded by the browser.
 *
 * The browser has a decoder for every format it shows; one in the wasm
 * would cost what a PNG encoder did (see `graphicgene_render::export`). So
 * the page decodes a picture file to pixels and hands both to the core,
 * which keeps the file in the document and draws the pixels. Pixels are
 * never saved: after a load, or a paste from another document, the core
 * lists the pictures it has none for (`imagesVersion` moves), and
 * `loadMissingImages` decodes them again.
 */
import type { DecodedPixels, EditorHandle } from "@/editor";

/**
 * Pixels kept for a picture's longer side. A 6000 × 4000 photo is 96 MB
 * decoded, all in wasm memory; past this, it is decoded smaller. The layer
 * keeps the picture's real size, and the file is saved and exported whole.
 */
const MAX_SIDE = 4096;

/** What the core places: the file as PNG or JPEG, its size, its pixels. */
export type DecodedPicture = { file: Uint8Array; size: [number, number]; pixels: DecodedPixels };

function isPngOrJpeg(data: Uint8Array): boolean {
  const png = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  return png.every((b, i) => data[i] === b) || (data[0] === 0xff && data[1] === 0xd8 && data[2] === 0xff);
}

function canvasOf(width: number, height: number): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  return canvas;
}

/** A picture file's pixels, at most `MAX_SIDE` on the longer side, and its full size. */
async function decode(file: Blob): Promise<{ size: [number, number]; pixels: DecodedPixels; bitmap: ImageBitmap }> {
  const bitmap = await createImageBitmap(file);
  const size: [number, number] = [bitmap.width, bitmap.height];
  const scale = Math.min(1, MAX_SIDE / Math.max(bitmap.width, bitmap.height));
  const width = Math.max(1, Math.round(bitmap.width * scale));
  const height = Math.max(1, Math.round(bitmap.height * scale));
  const canvas = canvasOf(width, height);
  const context = canvas.getContext("2d");
  if (!context) throw new Error("no 2D canvas to decode with");
  context.drawImage(bitmap, 0, 0, width, height);
  const { data } = context.getImageData(0, 0, width, height);
  return { size, pixels: { width, height, rgba: new Uint8Array(data.buffer) }, bitmap };
}

/** A GIF, WebP or anything else the browser shows, as a PNG: what a document keeps. */
async function asPng(bitmap: ImageBitmap): Promise<Uint8Array> {
  const canvas = canvasOf(bitmap.width, bitmap.height);
  canvas.getContext("2d")?.drawImage(bitmap, 0, 0);
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  if (!blob) throw new Error("the picture could not be turned into a PNG");
  return new Uint8Array(await blob.arrayBuffer());
}

/** A picture file read for placing; rejects for a file the browser cannot show. */
export async function readPicture(file: Blob): Promise<DecodedPicture> {
  const data = new Uint8Array(await file.arrayBuffer());
  const { size, pixels, bitmap } = await decode(file);
  try {
    return { file: isPngOrJpeg(data) ? data : await asPng(bitmap), size, pixels };
  } finally {
    bitmap.close();
  }
}

/** Whether a file is one to place as a picture, by its type. */
export function isPicture(file: File): boolean {
  return file.type.startsWith("image/") && file.type !== "image/svg+xml";
}

/** The layer name for a file: its name without the extension. */
export function pictureName(file: File): string {
  return file.name.replace(/\.[^.]+$/, "");
}

const decoding = new WeakMap<EditorHandle, Set<string>>();

/** Decode the pictures the core has no pixels for. True if any came in. */
export async function loadMissingImages(editor: EditorHandle): Promise<boolean> {
  let busy = decoding.get(editor);
  if (!busy) decoding.set(editor, (busy = new Set()));
  const wanted = editor.missingImages().filter((key) => !busy.has(key));
  const done = await Promise.all(
    wanted.map(async (key) => {
      busy.add(key);
      try {
        const { data, type } = editor.imageFile(key);
        const { pixels, bitmap } = await decode(new Blob([data as Uint8Array<ArrayBuffer>], { type }));
        bitmap.close();
        return editor.supplyImage(key, pixels);
      } catch {
        // A file the browser cannot decode stays a grey box; it is still
        // saved and exported as it came.
        return false;
      } finally {
        busy.delete(key);
      }
    }),
  );
  return done.some(Boolean);
}
