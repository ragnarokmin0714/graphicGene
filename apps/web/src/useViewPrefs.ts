import { useEffect, useState } from "react";

const STORAGE_KEY = "graphicgene:view";

/** What the canvas shows around the artwork: per viewer, like the theme, never in the document. */
export type ViewPrefs = {
  rulers: boolean;
  grid: boolean;
  /** Moves and new shapes catch on the grid's lines. */
  gridSnap: boolean;
};

const DEFAULTS: ViewPrefs = { rulers: false, grid: false, gridSnap: false };

function read(): ViewPrefs {
  try {
    const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    return {
      rulers: stored.rulers === true,
      grid: stored.grid === true,
      gridSnap: stored.gridSnap === true,
    };
  } catch {
    // Storage can be unavailable (private mode, blocked site data).
    return DEFAULTS;
  }
}

/** Rulers and the grid, remembered between visits. */
export function useViewPrefs() {
  const [prefs, setPrefs] = useState<ViewPrefs>(read);
  useEffect(() => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
    } catch {
      // Not persisting is fine; the choice still applies for this session.
    }
  }, [prefs]);
  const toggle = (key: keyof ViewPrefs) => setPrefs((p) => ({ ...p, [key]: !p[key] }));
  return { prefs, toggle };
}
