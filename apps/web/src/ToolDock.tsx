import {
  Brush,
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
  Scissors,
  Slash,
  Slice,
  Square,
  Star,
  Type,
  Undo2,
} from "lucide-react";
import { Separator } from "@/components/ui/separator";
import type { Tool } from "@/editor";
import { IconButton } from "@/IconButton";

type Props = {
  tool: Tool;
  onToolChange: (tool: Tool) => void;
  onUndo: () => void;
  onRedo: () => void;
  canUndo: boolean;
  canRedo: boolean;
};

const TOOLS: { tool: Tool; label: string; icon: React.ReactNode }[] = [
  { tool: "select", label: "Select", icon: <MousePointer2 /> },
  { tool: "direct", label: "Direct select", icon: <MousePointer /> },
  { tool: "artboard", label: "Artboard", icon: <Frame /> },
  { tool: "rect", label: "Rectangle", icon: <Square /> },
  { tool: "ellipse", label: "Ellipse", icon: <Circle /> },
  { tool: "polygon", label: "Polygon", icon: <Hexagon /> },
  { tool: "star", label: "Star", icon: <Star /> },
  { tool: "line", label: "Line", icon: <Slash /> },
  { tool: "pen", label: "Pen", icon: <PenTool /> },
  { tool: "pencil", label: "Pencil", icon: <Pencil /> },
  { tool: "brush", label: "Brush", icon: <Brush /> },
  { tool: "scissors", label: "Scissors", icon: <Scissors /> },
  { tool: "knife", label: "Knife", icon: <Slice /> },
  { tool: "text", label: "Text", icon: <Type /> },
  { tool: "eyedropper", label: "Eyedropper", icon: <Pipette /> },
  { tool: "hand", label: "Hand", icon: <Hand /> },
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
      {TOOLS.map(({ tool, label, icon }) => (
        <IconButton
          key={tool}
          size="tool"
          side="top"
          label={label}
          icon={icon}
          onClick={() => props.onToolChange(tool)}
          command={`tool.${tool}`}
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
        command="edit.undo"
      />
      <IconButton
        size="tool"
        side="top"
        label="Redo"
        icon={<Redo2 />}
        onClick={props.onRedo}
        disabled={!props.canRedo}
        command="edit.redo"
      />
    </div>
  );
}
