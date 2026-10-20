import { useEffect, useLayoutEffect, useRef } from "react";

const isMac = /Mac|iPhone|iPad/.test(navigator.userAgent);

/** Modifier labels as the user's platform prints them. */
export const MOD = isMac ? "⌘" : "Ctrl";
export const SHIFT = isMac ? "⇧" : "Shift";
export const ALT = isMac ? "⌥" : "Alt";

export type Shortcut = {
  /** The command it runs, for the shortcuts page (`commands.ts`); left out for keys that cannot be changed. */
  id?: string;
  /** `KeyboardEvent.key`, lower-cased. */
  key?: string;
  /**
   * `KeyboardEvent.code`, for keys whose `key` depends on the layout and on
   * Shift — Shift+1 is "!" on one keyboard and something else on the next.
   */
  code?: string;
  mod?: boolean;
  shift?: boolean;
  /** Alt (Option on a Mac); without it, a shortcut never fires while Alt is held. */
  alt?: boolean;
  /** Keep firing while the key is held. Defaults to true only for modified shortcuts. */
  repeat?: boolean;
  /** Only in this set of shortcuts; in every set when left out. */
  keymap?: Keymap;
  run: () => void;
};

/**
 * Which set of shortcuts is in use where they disagree: graphicgene's own,
 * close to Figma's, or Illustrator's. Ctrl+D duplicates in one and
 * transforms again in the other, Ctrl+0 is 100% or fit, Ctrl+Y redoes or
 * shows outlines.
 */
export type Keymap = "default" | "illustrator";

/** What sets a shortcut off: a key — by character or by place — and its modifiers. */
export type Binding = Pick<Shortcut, "key" | "code" | "mod" | "shift" | "alt">;

/** The viewer's own keys, by keymap and command: each replaces the command's keys in that keymap; `[]` takes them away. */
export type ShortcutOverrides = Partial<Record<Keymap, Record<string, Binding[]>>>;

const sameBinding = (a: Binding, b: Binding) =>
  (a.key ?? "") === (b.key ?? "") &&
  (a.code ?? "") === (b.code ?? "") &&
  !!a.mod === !!b.mod &&
  !!a.shift === !!b.shift &&
  !!a.alt === !!b.alt;

/** The shortcuts in force in `keymap`, the viewer's keys in place of the defaults they replace. */
export function withOverrides(
  shortcuts: readonly Shortcut[],
  overrides: ShortcutOverrides,
  keymap: Keymap,
): Shortcut[] {
  const own = overrides[keymap] ?? {};
  const out = shortcuts.filter((s) => s.keymap === undefined || s.keymap === keymap);
  const kept = out.filter((s) => !(s.id && s.id in own));
  for (const [id, bindings] of Object.entries(own)) {
    const command = shortcuts.find((s) => s.id === id && (s.keymap === undefined || s.keymap === keymap));
    if (!command) continue;
    for (const binding of bindings) kept.push({ ...binding, id, run: command.run, repeat: command.repeat });
  }
  return kept;
}

/** The commands whose keys in force include `binding`, but for `except`. */
export function boundTo(shortcuts: readonly Shortcut[], binding: Binding, except: string): string[] {
  return [
    ...new Set(shortcuts.filter((s) => s.id && s.id !== except && sameBinding(s, binding)).map((s) => s.id!)),
  ];
}

/** Keys whose character Shift or Alt changes are taken by their place; letters by character, as Zhuyin allows. */
const BY_PLACE = /^(?:Digit\d|Bracket(?:Left|Right)|Quote|Backslash|Minus|Equal|Semicolon|Comma|Period|Slash|Backquote)$/;

/** The binding a key press makes, or null for a modifier pressed alone. */
export function bindingOf(event: KeyboardEvent): Binding | null {
  if (["Control", "Meta", "Shift", "Alt", "AltGraph", "CapsLock"].includes(event.key)) return null;
  const binding: Binding = BY_PLACE.test(event.code) ? { code: event.code } : { key: keyOf(event) };
  if (event.ctrlKey || event.metaKey) binding.mod = true;
  if (event.shiftKey) binding.shift = true;
  if (event.altKey) binding.alt = true;
  return binding;
}

const PLACE_NAMES: Record<string, string> = {
  BracketLeft: "[",
  BracketRight: "]",
  Quote: "'",
  Backslash: "\\",
  Minus: "−",
  Equal: "=",
  Semicolon: ";",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Backquote: "`",
};

/** A binding as the menus print it: "Ctrl Shift G". */
export function bindingLabel(binding: Binding): string {
  const name = binding.code
    ? (PLACE_NAMES[binding.code] ?? binding.code.replace(/^Digit/, ""))
    : (binding.key ?? "");
  const shown = name.length === 1 ? name.toUpperCase() : name[0].toUpperCase() + name.slice(1);
  return [binding.mod && MOD, binding.alt && ALT, binding.shift && SHIFT, shown].filter(Boolean).join(" ");
}

/**
 * The key a shortcut means by an event: `key` lower-cased — or, when an
 * input method or a layout such as Zhuyin turns a letter or digit key into
 * something else ("Process", "ㄒ"), that key's place on a US keyboard, so
 * single-key tools keep working with Chinese input switched on.
 */
export function keyOf(event: KeyboardEvent): string {
  const key = event.key.toLowerCase();
  if (key.length === 1 && key >= " " && key <= "~") return key;
  const place = /^(?:Key|Digit)(.)$/.exec(event.code);
  return place ? place[1].toLowerCase() : key;
}

/**
 * Window-level keyboard shortcuts.
 *
 * Ignored while focus is in a text field, so the text tool and property
 * inputs can take the same keys, and for keys a control has already handled
 * (`preventDefault`): the Escape that closes a popover must not also
 * deselect. By default auto-repeat only fires modified shortcuts: holding
 * Ctrl+Z steps back through history, holding Delete must not keep deleting.
 * Arrow nudges opt in with `repeat`.
 */
export function useShortcuts(shortcuts: readonly Shortcut[], keymap: Keymap = "default") {
  const latest = useRef(shortcuts);
  const latestKeymap = useRef(keymap);
  useLayoutEffect(() => {
    latest.current = shortcuts;
    latestKeymap.current = keymap;
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // A key something already handled — Escape closing a menu, or ending
      // a scrub — is not a shortcut as well.
      if (event.defaultPrevented) return;
      // A text field takes its own keys, and the shortcuts page is not the
      // document's.
      if (
        event.target instanceof Element &&
        event.target.closest("input, textarea, select, [contenteditable], [data-shortcuts-page]")
      ) {
        return;
      }
      const mod = event.metaKey || event.ctrlKey;
      const key = keyOf(event);
      const hit = latest.current.find(
        (s) =>
          (s.keymap === undefined || s.keymap === latestKeymap.current) &&
          (s.key === key || (s.code !== undefined && s.code === event.code)) &&
          !!s.mod === mod &&
          !!s.shift === event.shiftKey &&
          !!s.alt === event.altKey,
      );
      if (!hit) return;
      event.preventDefault();
      if (event.repeat && !(hit.repeat ?? hit.mod)) return;
      hit.run();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}
