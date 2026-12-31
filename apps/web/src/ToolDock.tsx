import {
  Circle,
  Frame,
  Hand,
  Hexagon,
  MousePointer,
  MousePointer2,
  PenTool,
  Pencil,
  Pipette,
  Redo2,
  Slash,
  Square,
  Star,
  Type,
  Undo2,
} from "lucide-react";
import { Separator } from "@/components/ui/separator";
import type { Tool } from "@/editor";
import { IconButton } from "@/IconButton";
import { type Keymap, MOD, SHIFT } from "@/shortcuts";


type Props = {
  tool: Tool;
  onToolChange: (tool: Tool) => void;
  onUndo: () => void;
  onRedo: () => void;
  canUndo: boolean;
  canRedo: boolean;
  /** Tooltips name the letter of the set of shortcuts in use. */
  keymap: Keymap;
};

/** `key` is the tool's letter, when it has one; polygon and star have none, as in Illustrator. */
const TOOLS: { tool: Tool; label: string; icon: React.ReactNode; key?: string; illustrator?: string }[] = [
  { tool: "select", label: "Select", icon: <MousePointer2 />, key: "V" },
  { tool: "direct", label: "Direct select", icon: <MousePointer />, key: "A" },
  { tool: "artboard", label: "Artboard", icon: <Frame />, key: "Shift O" },
  { tool: "rect", label: "Rectangle", icon: <Square />, key: "R", illustrator: "M" },
  { tool: "ellipse", label: "Ellipse", icon: <Circle />, key: "O", illustrator: "L" },
  { tool: "polygon", label: "Polygon", icon: <Hexagon /> },
  { tool: "star", label: "Star", icon: <Star /> },
  { tool: "line", label: "Line", icon: <Slash />, key: "\\" },
  { tool: "pen", label: "Pen", icon: <PenTool />, key: "P" },
  { tool: "pencil", label: "Pencil", icon: <Pencil />, key: "N" },
  { tool: "text", label: "Text", icon: <Type />, key: "T" },
  { tool: "eyedropper", label: "Eyedropper", icon: <Pipette />, key: "I" },
  { tool: "hand", label: "Hand", icon: <Hand />, key: "H" },
];

/**
 * The floating dock over the canvas. Tools and history live here, next to
 * the work, rather than in the header.
 */
export function ToolDock(props: Props) {
  return (
    <div
      role="toolbar"
      aria-label="Tools"
      // Between the panels whatever the window: it wraps rather than cover them.
      className="bg-card/85 shadow-float absolute inset-x-2 bottom-4 mx-auto flex w-fit flex-wrap items-center justify-center gap-0.5 rounded-xl border p-1 backdrop-blur-md"
    >
      {TOOLS.map(({ tool, label, icon, key, illustrator }) => (
        <IconButton
          key={tool}
          size="tool"
          side="top"
          label={label}
          icon={icon}
          onClick={() => props.onToolChange(tool)}
          shortcut={key ? [(props.keymap === "illustrator" && illustrator) || key] : undefined}
          active={props.tool === tool}
        />
      ))}
      <Separator orientation="vertical" className="mx-1 !h-5" />
      <IconButton
        size="tool"
        side="top"
        label="Undo"
        icon={<Undo2 />}
        onClick={props.onUndo}
        disabled={!props.canUndo}
        shortcut={[MOD, "Z"]}
      />
      <IconButton
        size="tool"
        side="top"
        label="Redo"
        icon={<Redo2 />}
        onClick={props.onRedo}
        disabled={!props.canRedo}
        shortcut={[MOD, SHIFT, "Z"]}
      />
    </div>
  );
}
