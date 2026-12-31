import { Frame, Plus, ScanSearch } from "lucide-react";
import { useState } from "react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { IconButton } from "@/IconButton";
import { RenameInput } from "@/LayerPanel";

/** One artboard, its size in document units. */
export type BoardRow = { id: string; name: string; width: number; height: number };

/** What the list asks of the core; each is one undo step, except picking. */
export type BoardActions = {
  select: (id: string) => void;
  /** Pick it and fit it in the view. */
  show: (id: string) => void;
  add: () => void;
  rename: (id: string, name: string) => void;
  move: (id: string, index: number) => void;
  remove: (id: string) => void;
};

/**
 * The document's artboards under its layers, in the order a PDF pages them.
 * A click picks one, with the artboard tool; a double-click renames it, as
 * it does a layer; the button at its end goes to it.
 */
export function ArtboardList({
  artboards,
  current,
  picked,
  actions,
}: {
  artboards: BoardRow[];
  current: string;
  /** The current one is picked, not only worked on. */
  picked: boolean;
  actions: BoardActions;
}) {
  const [renaming, setRenaming] = useState<string | null>(null);
  const size = (n: number) => Math.round(n * 100) / 100;
  return (
    <section aria-label="Artboards" className="flex max-h-2/5 shrink-0 flex-col border-t">
      <div className="h-bar flex shrink-0 items-center gap-2 pr-2 pl-3">
        <h2 className="font-semibold">Artboards</h2>
        <span className="bg-muted text-muted-foreground text-label rounded px-1.5 font-medium tabular-nums">
          {artboards.length}
        </span>
        <span className="ml-auto">
          <IconButton size="icon-xs" side="top" label="Add artboard" icon={<Plus />} onClick={actions.add} />
        </span>
      </div>
      <div role="list" className="overflow-y-auto px-1.5 pb-1.5">
        {artboards.map((board, index) => (
          <ContextMenu key={board.id}>
            <ContextMenuTrigger asChild>
              <div
                role="listitem"
                data-board={board.name}
                data-selected={(picked && board.id === current) || undefined}
                aria-current={board.id === current || undefined}
                className="group h-row hover:bg-accent data-selected:bg-primary/12 dark:data-selected:bg-primary/22 flex cursor-default items-center gap-2 rounded-md pr-1 pl-2 transition-colors"
                onClick={() => actions.select(board.id)}
                onDoubleClick={() => setRenaming(board.id)}
              >
                <Frame className="text-muted-foreground group-data-selected:text-primary size-3.5 shrink-0" />
                {renaming === board.id ? (
                  <RenameInput
                    label="Artboard in list"
                    name={board.name}
                    onDone={(name) => {
                      setRenaming(null);
                      if (name !== null) actions.rename(board.id, name);
                    }}
                  />
                ) : (
                  <span className={board.id === current ? "truncate font-medium" : "truncate"}>{board.name}</span>
                )}
                <span className="text-muted-foreground text-label ml-auto shrink-0 tabular-nums">
                  {size(board.width)} × {size(board.height)}
                </span>
                <button
                  type="button"
                  aria-label={`Go to ${board.name}`}
                  className="text-muted-foreground hover:text-foreground grid size-5 shrink-0 place-items-center rounded opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [&_svg]:size-3.5"
                  onClick={(event) => {
                    event.stopPropagation();
                    actions.show(board.id);
                  }}
                  onDoubleClick={(event) => event.stopPropagation()}
                >
                  <ScanSearch />
                </button>
              </div>
            </ContextMenuTrigger>
            <ContextMenuContent className="min-w-40" onCloseAutoFocus={(event) => event.preventDefault()}>
              <ContextMenuItem onSelect={() => setRenaming(board.id)}>Rename</ContextMenuItem>
              <ContextMenuItem onSelect={() => actions.show(board.id)}>Go to</ContextMenuItem>
              <ContextMenuSeparator />
              <ContextMenuItem disabled={index === 0} onSelect={() => actions.move(board.id, index - 1)}>
                Move up
              </ContextMenuItem>
              <ContextMenuItem
                disabled={index === artboards.length - 1}
                onSelect={() => actions.move(board.id, index + 1)}
              >
                Move down
              </ContextMenuItem>
              <ContextMenuSeparator />
              {/* A document keeps one. */}
              <ContextMenuItem
                variant="destructive"
                disabled={artboards.length < 2}
                onSelect={() => actions.remove(board.id)}
              >
                Delete
              </ContextMenuItem>
            </ContextMenuContent>
          </ContextMenu>
        ))}
      </div>
    </section>
  );
}
