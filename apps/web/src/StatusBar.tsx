import { ChevronUp } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { MenuKey } from "@/keys";

/** The view: zoom, snapping, outlines, rulers and the grid — per-viewer settings, never saved. */
export type ViewActions = {
  zoomIn: () => void;
  zoomOut: () => void;
  zoomTo100: () => void;
  zoomToFit: () => void;
  snapping: boolean;
  toggleSnapping: () => void;
  outline: boolean;
  toggleOutline: () => void;
  rulers: boolean;
  toggleRulers: () => void;
  grid: boolean;
  toggleGrid: () => void;
  gridSnap: boolean;
  toggleGridSnap: () => void;
};

type Props = {
  /** The artboard, in document units. */
  artboard: { width: number; height: number };
  /** Screen pixels per document unit: 1 is 100%. */
  zoom: number;
  viewActions: ViewActions;
  layerCount: number;
  selectionCount: number;
  /** How to use the current tool or mode, when that is not obvious. */
  hint: string | null;
  notice: string | null;
};

export function StatusBar({
  artboard,
  zoom,
  viewActions,
  layerCount,
  selectionCount,
  hint,
  notice,
}: Props) {
  return (
    <footer className="bg-card text-muted-foreground text-label h-status flex shrink-0 items-center gap-3 border-t px-3 tabular-nums">
      <span>
        {artboard.width} × {artboard.height} px
      </span>
      <span aria-hidden="true" className="bg-border h-3 w-px" />
      <ViewMenu zoom={zoom} actions={viewActions} />
      <span aria-hidden="true" className="bg-border h-3 w-px" />
      <span>
        {layerCount} {layerCount === 1 ? "layer" : "layers"}
      </span>
      {selectionCount > 0 && (
        <>
          <span aria-hidden="true" className="bg-border h-3 w-px" />
          <span className="text-primary font-medium">{selectionCount} selected</span>
        </>
      )}
      <span className="ml-auto flex min-w-0 items-center gap-3">
        {hint && <span className="text-foreground/70 truncate">{hint}</span>}
        {notice && (
          <>
            {hint && <span aria-hidden="true" className="bg-border h-3 w-px shrink-0" />}
            <span role="status" className="shrink-0">
              {notice}
            </span>
          </>
        )}
      </span>
    </footer>
  );
}

function ViewMenu({ zoom, actions }: { zoom: number; actions: ViewActions }) {
  // Below 10%, a decimal keeps small zooms from all reading "0%" or "1%".
  const percent = zoom < 0.1 ? (zoom * 100).toFixed(1) : String(Math.round(zoom * 100));
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          aria-label={`Zoom ${percent}%`}
          className="text-label text-muted-foreground -mx-1.5 h-5 gap-0.5 px-1.5 font-normal tabular-nums"
        >
          {percent}%
          <ChevronUp className="size-3 opacity-60" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="start" className="min-w-44">
        <DropdownMenuItem onSelect={actions.zoomIn}>
          Zoom in
          <MenuKey command="view.zoomIn" />
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={actions.zoomOut}>
          Zoom out
          <MenuKey command="view.zoomOut" />
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={actions.zoomTo100}>
          Zoom to 100%
          <MenuKey command="view.zoom100" />
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={actions.zoomToFit}>
          Zoom to fit
          <MenuKey command="view.fit" />
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        {/* Hold Ctrl (⌘) during a drag to skip snapping just that once. */}
        <DropdownMenuCheckboxItem checked={actions.snapping} onCheckedChange={actions.toggleSnapping}>
          Snap to layers
          <MenuKey command="view.snapping" />
        </DropdownMenuCheckboxItem>
        <DropdownMenuCheckboxItem checked={actions.gridSnap} onCheckedChange={actions.toggleGridSnap}>
          Snap to grid
          <MenuKey command="view.gridSnap" />
        </DropdownMenuCheckboxItem>
        <DropdownMenuSeparator />
        <DropdownMenuCheckboxItem checked={actions.rulers} onCheckedChange={actions.toggleRulers}>
          Rulers
          <MenuKey command="view.rulers" />
        </DropdownMenuCheckboxItem>
        <DropdownMenuCheckboxItem checked={actions.grid} onCheckedChange={actions.toggleGrid}>
          Grid
          <MenuKey command="view.grid" />
        </DropdownMenuCheckboxItem>
        <DropdownMenuCheckboxItem checked={actions.outline} onCheckedChange={actions.toggleOutline}>
          Outlines
          <MenuKey command="view.outline" />
        </DropdownMenuCheckboxItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
