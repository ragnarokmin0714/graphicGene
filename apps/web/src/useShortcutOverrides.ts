import { useEffect, useState } from "react";
import type { ShortcutOverrides } from "@/shortcuts";

const STORAGE_KEY = "graphicgene:shortcuts";

function read(): ShortcutOverrides {
  try {
    const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    return stored && typeof stored === "object" ? (stored as ShortcutOverrides) : {};
  } catch {
    // Storage can be unavailable (private mode, blocked site data).
    return {};
  }
}

/** The viewer's own keys, per keymap: kept between visits, like the keymap itself. */
export function useShortcutOverrides() {
  const [overrides, setOverrides] = useState<ShortcutOverrides>(read);
  useEffect(() => {
    try {
      if (Object.keys(overrides).length === 0) localStorage.removeItem(STORAGE_KEY);
      else localStorage.setItem(STORAGE_KEY, JSON.stringify(overrides));
    } catch {
      // Not persisting is fine; the keys still apply for this session.
    }
  }, [overrides]);
  return { overrides, setOverrides };
}
