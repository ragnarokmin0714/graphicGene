import { ChevronDown, FileDown, FolderOpen, ImageDown, ImagePlus } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Separator } from "@/components/ui/separator";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { IconButton } from "@/IconButton";
import { Logo } from "@/Logo";
import { type Keymap, MOD, SHIFT } from "@/shortcuts";
import { ThemeMenu } from "@/ThemeMenu";

type Props = {
  /** In the desktop app, files are saved where the user picks; in a browser, downloaded. */
  desktop: boolean;
  onOpen: () => void;
  /** Pick a picture file to place in the document. */
  onPlace: () => void;
  onDownload: () => void;
  /** With `selection`, the exports are of the selected layers alone, cropped to them. */
  /** With `all`, one file for each artboard; else the current one's. */
  onExportSvg: (selection: boolean, all: boolean) => void;
  /** A page per artboard, always. */
  onExportPdf: (selection: boolean) => void;
  /** `scale` pixels per document unit; `transparent` leaves out the white page. */
  onExportPng: (scale: number, transparent: boolean, selection: boolean, all: boolean) => void;
  hasSelection: boolean;
  artboardCount: number;
  keymap: Keymap;
  onKeymap: (keymap: Keymap) => void;
  /** Open the shortcuts page. */
  onShortcuts: () => void;
};

/** PNG scales offered, as in every design tool's export menu. */
const PNG_SCALES = [1, 2, 3];

export function Header({
  desktop,
  onOpen,
  onPlace,
  onDownload,
  onExportSvg,
  onExportPdf,
  onExportPng,
  hasSelection,
  artboardCount,
  keymap,
  onKeymap,
  onShortcuts,
}: Props) {
  // A per-viewer choice, like the theme: not part of the document.
  const [transparent, setTransparent] = useState(false);
  const [selectionOnly, setSelectionOnly] = useState(false);
  // Only while there is a selection; the tick waits for the next one.
  const selection = selectionOnly && hasSelection;
  const [allBoards, setAllBoards] = useState(false);
  // Each artboard, while there are several and not just the selection.
  const all = allBoards && artboardCount > 1 && !selection;
  return (
    <header className="bg-card h-bar flex shrink-0 items-center gap-1 border-b px-3">
      <Logo className="size-5" />
      <span className="ml-1.5 text-[13px] font-semibold tracking-tight">graphicgene</span>
      <span className="bg-muted text-muted-foreground text-label ml-2 rounded px-1.5 py-px font-medium tabular-nums">
        v{__APP_VERSION__} preview
      </span>

      <div className="ml-auto flex items-center gap-0.5">
        <IconButton
          label="Open project or SVG"
          icon={<FolderOpen />}
          onClick={onOpen}
          shortcut={[MOD, "O"]}
        />
        <IconButton label="Place image" icon={<ImagePlus />} onClick={onPlace} shortcut={[MOD, SHIFT, "P"]} />
        <IconButton
          label={desktop ? "Save project file as…" : "Download project file"}
          icon={<FileDown />}
          onClick={onDownload}
        />
        <Separator orientation="vertical" className="mx-1.5 !h-4" />
        {/* The one primary action in the chrome: getting the artwork out. */}
        <DropdownMenu>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
                <Button variant="default">
                  <ImageDown />
                  Export
                  <ChevronDown className="-mr-0.5 opacity-70" />
                </Button>
              </DropdownMenuTrigger>
            </TooltipTrigger>
            <TooltipContent side="bottom" sideOffset={6}>
              {desktop ? "Save the artwork as SVG, PDF or PNG" : "Download the artwork as SVG, PDF or PNG"}
            </TooltipContent>
          </Tooltip>
          <DropdownMenuContent align="end" className="min-w-52">
            <DropdownMenuItem onSelect={() => onExportSvg(selection, all)}>
              SVG
              <DropdownMenuShortcut>
                {MOD} {SHIFT} E
              </DropdownMenuShortcut>
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => onExportPdf(selection)}>
              PDF
              <DropdownMenuShortcut>for print</DropdownMenuShortcut>
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            {PNG_SCALES.map((scale) => (
              <DropdownMenuItem key={scale} onSelect={() => onExportPng(scale, transparent, selection, all)}>
                PNG
                <DropdownMenuShortcut>{scale}×</DropdownMenuShortcut>
              </DropdownMenuItem>
            ))}
            <DropdownMenuCheckboxItem
              checked={transparent}
              onCheckedChange={(checked) => setTransparent(checked === true)}
              // Ticking it keeps the menu open, so a PNG can follow.
              onSelect={(event) => event.preventDefault()}
            >
              Transparent background
            </DropdownMenuCheckboxItem>
            <DropdownMenuSeparator />
            <DropdownMenuCheckboxItem
              checked={selection}
              disabled={!hasSelection}
              onCheckedChange={(checked) => setSelectionOnly(checked === true)}
              onSelect={(event) => event.preventDefault()}
            >
              Selection only
            </DropdownMenuCheckboxItem>
            <DropdownMenuCheckboxItem
              checked={all}
              disabled={artboardCount < 2 || selection}
              onCheckedChange={(checked) => setAllBoards(checked === true)}
              onSelect={(event) => event.preventDefault()}
            >
              All artboards, a file each
            </DropdownMenuCheckboxItem>
          </DropdownMenuContent>
        </DropdownMenu>
        <Separator orientation="vertical" className="mx-1.5 !h-4" />
        <ThemeMenu keymap={keymap} onKeymap={onKeymap} onShortcuts={onShortcuts} />
      </div>
    </header>
  );
}
