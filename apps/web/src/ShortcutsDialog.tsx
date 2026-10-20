import { RotateCcw } from "lucide-react";
import { useEffect, useState } from "react";
import { COMMANDS } from "@/commands";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";
import {
  type Binding,
  bindingLabel,
  bindingOf,
  boundTo,
  type Keymap,
  type Shortcut,
  type ShortcutOverrides,
  withOverrides,
} from "@/shortcuts";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  keymap: Keymap;
  /** Every shortcut as App declares it, before the viewer's own keys. */
  shortcuts: readonly Shortcut[];
  overrides: ShortcutOverrides;
  onOverrides: (overrides: ShortcutOverrides) => void;
};

/**
 * The shortcuts page: each command's keys in the keymap in use, and a new
 * key for any of them, recorded from the next press. A key another command
 * had is taken from it, and the page says so. Kept per viewer, per keymap.
 */
export function ShortcutsDialog({ open, onOpenChange, keymap, shortcuts, overrides, onOverrides }: Props) {
  const [recording, setRecording] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const inForce = withOverrides(shortcuts, overrides, keymap);
  const own = overrides[keymap] ?? {};

  // A command declared without keys is there only to be given some.
  const keysOf = (id: string) => inForce.filter((s) => s.id === id && (s.key || s.code));
  const set = (changes: Record<string, Binding[] | undefined>) => {
    const next = { ...own };
    for (const [id, bindings] of Object.entries(changes)) {
      if (bindings === undefined) delete next[id];
      else next[id] = bindings;
    }
    onOverrides({ ...overrides, [keymap]: next });
  };

  // The next press, while recording, is the new key. Taken before anything
  // else sees it: it must not also run whatever it is bound to now.
  useEffect(() => {
    if (!recording) return;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") {
        setRecording(null);
        return;
      }
      const binding = bindingOf(event);
      if (!binding) return;
      const label = COMMANDS.find((c) => c.id === recording)?.label;
      const changes: Record<string, Binding[]> = { [recording]: [binding] };
      const taken = boundTo(inForce, binding, recording);
      for (const other of taken) {
        changes[other] = keysOf(other)
          .filter((s) => bindingLabel(s) !== bindingLabel(binding))
          .map(({ key, code, mod, shift, alt }) => ({ key, code, mod, shift, alt }));
      }
      set(changes);
      const names = taken.map((id) => COMMANDS.find((c) => c.id === id)?.label).filter(Boolean);
      setNote(
        names.length
          ? `${bindingLabel(binding)} is now ${label}, no longer ${names.join(", ")}`
          : `${bindingLabel(binding)} is now ${label}`,
      );
      setRecording(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });

  const groups = [...new Set(COMMANDS.map((c) => c.group))];
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setRecording(null);
        setNote(null);
        onOpenChange(next);
      }}
    >
      <DialogContent aria-label="Keyboard shortcuts" data-shortcuts-page>
        <DialogTitle>Keyboard shortcuts</DialogTitle>
        <DialogDescription>
          {keymap === "illustrator" ? "Illustrator's" : "graphicgene's"} keys. Pick a command's keys and press the new
          ones; Esc keeps the old. Yours stay in this browser.
        </DialogDescription>
        <p role="status" className="text-label min-h-4">
          {recording ? "Press the new keys…" : note}
        </p>
        <div className="-mx-1 flex-1 overflow-y-auto px-1">
          {groups.map((group) => (
            <section key={group} className="pb-2">
              <h3 className="text-label text-muted-foreground py-1 font-semibold">{group}</h3>
              {COMMANDS.filter((c) => c.group === group).map((command) => {
                const keys = keysOf(command.id);
                const changed = command.id in own;
                return (
                  <div key={command.id} className="text-ui flex h-7 items-center gap-2">
                    <span className="flex-1 truncate">{command.label}</span>
                    {changed && (
                      <Button
                        size="icon-xs"
                        aria-label={`Reset ${command.label}`}
                        onClick={() => set({ [command.id]: undefined })}
                      >
                        <RotateCcw />
                      </Button>
                    )}
                    <Button
                      aria-label={`Change ${command.label}`}
                      aria-pressed={recording === command.id}
                      className="min-w-24 justify-end gap-1 font-normal"
                      onClick={() => setRecording(recording === command.id ? null : command.id)}
                    >
                      {recording === command.id ? (
                        <span className="text-primary">Press keys</span>
                      ) : keys.length ? (
                        keys.map((k, i) => <Kbd key={i}>{bindingLabel(k)}</Kbd>)
                      ) : (
                        <span className="text-muted-foreground">None</span>
                      )}
                    </Button>
                  </div>
                );
              })}
            </section>
          ))}
        </div>
        <div className="flex justify-end">
          <Button
            disabled={Object.keys(own).length === 0}
            onClick={() => {
              const { [keymap]: _, ...rest } = overrides;
              onOverrides(rest);
              setNote("Every key is back as it came");
            }}
          >
            Reset all
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
