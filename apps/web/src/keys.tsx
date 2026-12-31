import { createContext, useContext } from "react";
import { DropdownMenuShortcut } from "@/components/ui/dropdown-menu";
import { bindingLabel, type Shortcut } from "@/shortcuts";

/** Each command's first key in force, as printed: "Ctrl Shift G". */
export type KeyLabels = Record<string, string>;

/**
 * The keys in force, for whatever prints one: tooltips and menus name a
 * command (`commands.ts`), never a key, so they follow the keymap and the
 * viewer's own keys.
 */
const Labels = createContext<KeyLabels>({});
export const KeyLabelsProvider = Labels.Provider;

export function labelsOf(inForce: readonly Shortcut[]): KeyLabels {
  const labels: KeyLabels = {};
  for (const s of inForce) if (s.id && (s.key || s.code)) labels[s.id] ??= bindingLabel(s);
  return labels;
}

export function useKeyLabel(command: string | undefined): string | undefined {
  const labels = useContext(Labels);
  return command ? labels[command] : undefined;
}

/** A command's key at the end of a menu item; nothing when it has none. */
export function MenuKey({ command }: { command: string }) {
  const label = useKeyLabel(command);
  return label ? <DropdownMenuShortcut>{label}</DropdownMenuShortcut> : null;
}
