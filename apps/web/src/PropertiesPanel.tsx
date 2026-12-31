import {
  ALargeSmall,
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignHorizontalDistributeCenter,
  AlignHorizontalSpaceAround,
  AlignStartHorizontal,
  AlignStartVertical,
  AlignVerticalDistributeCenter,
  AlignVerticalSpaceAround,
  Ban,
  Blend,
  Bold,
  ChevronDown,
  Columns3,
  Component,
  Droplet,
  FlipHorizontal2,
  FlipVertical2,
  Link,
  Minus,
  MoveHorizontal,
  MoveVertical,
  Plus,
  RotateCcw,
  Rows3,
  Scan,
  SlidersHorizontal,
  Spline,
  SquareRoundCorner,
  SquareSquare,
  SquaresExclude,
  SquaresIntersect,
  SquaresSubtract,
  SquaresUnite,
  TextAlignCenter,
  TextAlignEnd,
  TextAlignStart,
  UnfoldVertical,
  Unlink,
  WrapText,
} from "lucide-react";
import { memo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { ColorPicker } from "@/ColorPicker";
import { isRgba, toCss } from "@/color";
import type {
  Alignment,
  Axis,
  BlendModeName,
  Brush,
  Combine,
  FillKind,
  GradientFill,
  Mixed,
  Properties,
  PropertyChange,
  Rgba,
  Shadow,
  Stack,
  StackAlign,
  StrokeCap,
  StrokeJoin,
  TextAlign,
} from "@/editor";
import { FIELD, HexField, NumberField } from "@/fields";
import { IconButton } from "@/IconButton";
import { MOD } from "@/shortcuts";
import { FAMILY_NAMES } from "@/fonts";

export type PropertyActions = {
  /** Show a change without recording it: a scrub or a picker drag in progress. */
  onPreview: (change: PropertyChange) => void;
  /** Record what the previews changed, as one undo step. */
  onCommit: () => void;
  /** Drop the previews. */
  onCancel: () => void;
  /** A typed value, a step, a swatch: one undo step at once. */
  onSet: (change: PropertyChange) => void;
};

/** The four callbacks a number or colour field needs, made from the change a value stands for. */
type FieldHandlers = <T>(change: (value: T) => PropertyChange) => {
  onPreview: (value: T) => void;
  onCommit: () => void;
  onCancel: () => void;
  onSet: (value: T) => void;
};

export type ArrangeActions = {
  onAlign: (how: Alignment) => void;
  /** Combine the selected shapes into one, as Illustrator's Pathfinder. */
  onCombine: (how: Combine) => void;
  onDistribute: (axis: Axis) => void;
  onFlip: (axis: Axis) => void;
  /** Select every instance of the selected symbol. */
  onSelectInstances: () => void;
  onBreakSymbol: () => void;
  /** Lay the selected groups or layers out in a row or a column, or stop. */
  onStack: (how: "row" | "column" | "auto" | "none") => void;
  /** Layers inside a symbol keep their text, or their colours, in this copy alone. */
  onOwn: (what: "text" | "paint", on: boolean) => void;
  /** A path this far outside each selected shape; inside, when negative. */
  onOffset: (distance: number) => void;
  onOutlineStroke: () => void;
  /** Close the open path selected, or connect several. */
  onJoin: () => void;
};

type Props = PropertyActions &
  ArrangeActions & {
    /** From the core, identity-stable while unchanged; null with nothing selected. */
    properties: Properties | null;
    /** The artboard's size, shown — and set — when nothing is selected. */
    artboard: { id: string; name: string; width: number; height: number };
    onArtboard: (width: number, height: number) => void;
    onRenameArtboard: (id: string, name: string) => void;
    /** Families of the fonts the document brought, offered after the bundled ones. */
    fonts: string[];
    /** Pick a font file to add to the document. */
    onAddFont: () => void;
  };

/** Sizes people start from, in document units (CSS px; print sizes at 72 per inch). */
const ARTBOARD_PRESETS: { label: string; width: number; height: number }[] = [
  { label: "A4", width: 595, height: 842 },
  { label: "US Letter", width: 612, height: 792 },
  { label: "Full HD 1920 × 1080", width: 1920, height: 1080 },
  { label: "HD 1280 × 720", width: 1280, height: 720 },
  { label: "Square post 1080 × 1080", width: 1080, height: 1080 },
  { label: "Portrait post 1080 × 1350", width: 1080, height: 1350 },
  { label: "Story 1080 × 1920", width: 1080, height: 1920 },
  { label: "Phone 390 × 844", width: 390, height: 844 },
  { label: "Desktop 1440 × 1024", width: 1440, height: 1024 },
];

/** Pathfinder's shape modes, in Illustrator's order. */
const PATHFINDER: { how: Combine; label: string; icon: React.ReactNode }[] = [
  { how: "unite", label: "Unite", icon: <SquaresUnite /> },
  { how: "minusFront", label: "Minus front", icon: <SquaresSubtract /> },
  { how: "intersect", label: "Intersect", icon: <SquaresIntersect /> },
  { how: "exclude", label: "Exclude", icon: <SquaresExclude /> },
];

/** The align buttons, in the order design tools lay them out. */
const ALIGN_BUTTONS: { how: Alignment; label: string; icon: React.ReactNode }[] = [
  { how: "left", label: "Align left", icon: <AlignStartVertical /> },
  { how: "center-x", label: "Align horizontal centres", icon: <AlignCenterVertical /> },
  { how: "right", label: "Align right", icon: <AlignEndVertical /> },
  { how: "top", label: "Align top", icon: <AlignStartHorizontal /> },
  { how: "center-y", label: "Align vertical centres", icon: <AlignCenterHorizontal /> },
  { how: "bottom", label: "Align bottom", icon: <AlignEndHorizontal /> },
];

/** What a new fill or stroke starts as: Figma's grey fill, a black hairline. */
const NEW_FILL: Rgba = [217, 217, 217, 255];
const NEW_STROKE: Rgba = [0, 0, 0, 255];

/**
 * What is selected, as numbers and colours that can be changed: position,
 * size and rotation, opacity, fill and stroke.
 *
 * Every value comes from the core (`properties()`), and every change goes
 * back to it; nothing is kept here. Continuous controls preview and commit
 * once, so a scrub or a picker drag is one undo step, like a canvas drag.
 *
 * Memoised, with an identity-stable `properties`: it re-renders only when a
 * value it shows changes — though during a canvas drag that is every frame.
 */
export const PropertiesPanel = memo(function PropertiesPanel({ properties, ...actions }: Props) {
  return (
    <aside className="bg-card w-panel flex shrink-0 flex-col border-l" aria-label="Properties">
      <div className="h-bar flex shrink-0 items-center gap-2 px-3">
        <h2 className="font-semibold">Properties</h2>
        {properties && properties.count > 1 && (
          <span className="text-muted-foreground ml-auto tabular-nums">
            {properties.count} layers
          </span>
        )}
      </div>
      {properties ? (
        <Sections properties={properties} {...actions} />
      ) : (
        <>
          <ArtboardSection
            artboard={actions.artboard}
            onArtboard={actions.onArtboard}
            onRename={actions.onRenameArtboard}
          />
          <EmptyState />
        </>
      )}
    </aside>
  );
});

function Sections({
  properties: p,
  onPreview,
  onCommit,
  onCancel,
  onSet,
  onAlign,
  onDistribute,
  onCombine,
  onFlip,
  onSelectInstances,
  onBreakSymbol,
  onOwn,
  onStack,
  onOffset,
  onOutlineStroke,
  onJoin,
  fonts,
  onAddFont,
}: Props & { properties: Properties }) {
  /** The four callbacks a field needs, for one property. */
  const field: FieldHandlers = (change) => ({
    onPreview: (value) => onPreview(change(value)),
    onCommit,
    onCancel,
    onSet: (value) => onSet(change(value)),
  });

  return (
    <div className="flex-1 overflow-y-auto pb-3">
      {/* One layer aligns to the artboard, several to their combined box. */}
      <Section title={p.count > 1 ? "Align" : "Align to artboard"}>
        {/* Eight in a row: the panel is wide enough for them at 24 px. */}
        <div className="-mx-1 flex items-center [&_svg]:size-3.5!">
          {ALIGN_BUTTONS.map(({ how, label, icon }) => (
            <IconButton key={how} size="icon-xs" label={label} icon={icon} onClick={() => onAlign(how)} />
          ))}
          <span className="bg-border mx-1 h-4 w-px" />
          <IconButton
            size="icon-xs"
            label="Distribute horizontal spacing"
            icon={<AlignHorizontalDistributeCenter />}
            disabled={p.count < 3}
            onClick={() => onDistribute("horizontal")}
          />
          <IconButton
            size="icon-xs"
            label="Distribute vertical spacing"
            icon={<AlignVerticalDistributeCenter />}
            disabled={p.count < 3}
            onClick={() => onDistribute("vertical")}
          />
        </div>
        {p.gapX !== undefined && p.gapY !== undefined && (
          <div className="grid grid-cols-2 gap-1.5">
            <NumberField
              name="Horizontal gap"
              label={<AlignHorizontalSpaceAround />}
              value={p.gapX}
              {...field((gapX: number) => ({ gapX }))}
            />
            <NumberField
              name="Vertical gap"
              label={<AlignVerticalSpaceAround />}
              value={p.gapY}
              {...field((gapY: number) => ({ gapY }))}
            />
          </div>
        )}
      </Section>

      {p.count > 1 && (
        <Section title="Pathfinder">
          <div className="flex items-center gap-0.5">
            {PATHFINDER.map(({ how, label, icon }) => (
              <IconButton key={how} label={label} icon={icon} onClick={() => onCombine(how)} />
            ))}
          </div>
        </Section>
      )}

      <Section title="Position">
        <div className="grid grid-cols-2 gap-1.5">
          <NumberField name="X" label="X" value={p.x} {...field((x: number) => ({ x }))} />
          <NumberField name="Y" label="Y" value={p.y} {...field((y: number) => ({ y }))} />
          <NumberField
            name="Width"
            label="W"
            value={p.width}
            min={0.01}
            {...field((width: number) => ({ width }))}
          />
          <NumberField
            name="Height"
            label="H"
            value={p.height}
            min={0.01}
            {...field((height: number) => ({ height }))}
          />
          <NumberField
            name="Rotation"
            label={<RotateCcw />}
            value={p.rotation}
            unit="°"
            {...field((rotation: number) => ({ rotation }))}
          />
          <div className="flex items-center gap-1 [&_svg]:size-3.5!">
            <IconButton
              size="icon-xs"
              label="Flip horizontal"
              // lucide names these after the axis, not the way they flip.
              icon={<FlipVertical2 />}
              command="arrange.flipHorizontal"
              onClick={() => onFlip("horizontal")}
            />
            <IconButton
              size="icon-xs"
              label="Flip vertical"
              icon={<FlipHorizontal2 />}
              command="arrange.flipVertical"
              onClick={() => onFlip("vertical")}
            />
          </div>
        </div>
      </Section>

      {(p.stack !== undefined || p.count > 1) && (
        <Section title="Auto layout">
          <div className="flex items-center gap-1.5">
            <Segmented
              label="Auto layout"
              options={STACKS}
              value={p.stack === "mixed" ? "mixed" : (p.stack?.axis ?? "none")}
              onSet={onStack}
            />
            {p.stack && p.stack !== "mixed" && (
              <Segmented
                label="Across it"
                options={STACK_ALIGNS[p.stack.axis]}
                value={p.stack.align}
                onSet={(stackAlign) => onSet({ stackAlign })}
              />
            )}
          </div>
          {p.stack && p.stack !== "mixed" && (
            <div className="grid grid-cols-2 gap-1.5">
              <NumberField
                name="Spacing"
                label="Gap"
                value={p.stack.gap}
                {...field((stackGap: number) => ({ stackGap }))}
              />
            </div>
          )}
        </Section>
      )}

      {p.instances !== undefined && (
        <Section title="Symbol">
          <div className="flex items-center gap-1 [&_svg]:size-3.5!">
            <span className="text-muted-foreground flex-1 truncate">
              {p.instances === 1 ? "The only one" : `${p.instances} linked`}
            </span>
            <IconButton size="icon-xs" label="Select all instances" icon={<Component />} onClick={onSelectInstances} />
            <IconButton
              size="icon-xs"
              label="Break symbol link"
              icon={<Unlink />}
              command="symbol.break"
              onClick={onBreakSymbol}
            />
          </div>
        </Section>
      )}

      {p.ownPaint !== undefined && (
        <Section title="Only in this copy">
          <div className="grid grid-cols-2 gap-1.5">
            <OwnToggle label="Colours" on={p.ownPaint} onSet={(on) => onOwn("paint", on)} />
            {p.ownText !== undefined && <OwnToggle label="Text" on={p.ownText} onSet={(on) => onOwn("text", on)} />}
          </div>
        </Section>
      )}

      <Section title="Layer">
        <div className="grid grid-cols-2 gap-1.5">
          <NumberField
            name="Opacity"
            label={<Blend />}
            value={p.opacity === "mixed" ? "mixed" : p.opacity * 100}
            unit="%"
            min={0}
            max={100}
            precision={0}
            {...field((percent: number) => ({ opacity: percent / 100 }))}
          />
          <BlendMenu mode={p.blendMode} onSet={(blendMode) => onSet({ blendMode })} />
        </div>
      </Section>

      <EffectsSection p={p} field={field} onSet={onSet} />

      <ShapeSection p={p} field={field} />

      {p.fill !== undefined && (
        <PathSection onOffset={onOffset} onOutlineStroke={onOutlineStroke} onJoin={onJoin} />
      )}

      {p.text && (
        <Section title="Text">
          <div className="flex items-center gap-1">
            <div className="min-w-0 flex-1">
              <FamilyMenu
                family={p.text.family}
                fonts={fonts}
                onAddFont={onAddFont}
                onSet={(fontFamily) => onSet({ fontFamily })}
              />
            </div>
            <IconButton
              label="Bold"
              icon={<Bold />}
              active={p.text.weight === 700}
              shortcut={[MOD, "B"]}
              onClick={() => onSet({ fontWeight: p.text?.weight === 700 ? 400 : 700 })}
            />
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            <NumberField
              name="Font size"
              label={<ALargeSmall />}
              value={p.text.size}
              min={1}
              {...field((fontSize: number) => ({ fontSize }))}
            />
            <NumberField
              name="Line height"
              label={<UnfoldVertical />}
              value={p.text.lineHeight}
              min={0.5}
              step={0.05}
              {...field((lineHeight: number) => ({ lineHeight }))}
            />
            <NumberField
              name="Tracking"
              label="VA"
              value={p.text.tracking}
              step={10}
              precision={0}
              {...field((tracking: number) => ({ tracking }))}
            />
          </div>
          <Segmented
            label="Text alignment"
            options={TEXT_ALIGNS}
            value={p.text.align}
            onSet={(textAlign) => onSet({ textAlign })}
          />
          {/* Auto: the box grows with its longest line. Fixed: lines wrap to its width. */}
          <div className="flex items-center gap-1.5">
            <Segmented
              label="Text box"
              options={BOX_KINDS}
              value={p.text.boxWidth === "mixed" ? "mixed" : p.text.boxWidth === null ? "auto" : "fixed"}
              onSet={(kind) => onSet({ fixedWidth: kind === "fixed" })}
            />
            {typeof p.text.boxWidth === "number" && (
              <NumberField
                name="Box width"
                label="W"
                value={p.text.boxWidth}
                min={1}
                className="flex-1"
                {...field((textWidth: number) => ({ textWidth }))}
              />
            )}
          </div>
        </Section>
      )}

      {p.fill !== undefined && (
        <FillSection fill={p.fill} onPreview={onPreview} onCommit={onCommit} onCancel={onCancel} onSet={onSet} />
      )}

      {p.stroke !== undefined && (
        <PaintSection
          title="Stroke"
          color={p.stroke}
          onAdd={() => onSet({ strokeColor: NEW_STROKE })}
          onRemove={() => onSet({ stroke: null })}
          {...field((strokeColor: Rgba) => ({ strokeColor }))}
        >
          {p.strokeWidth !== undefined && (
            <>
              <div className="grid grid-cols-2 gap-1.5">
                <NumberField
                  name="Stroke width"
                  label={<StrokeWidthIcon />}
                  value={p.strokeWidth}
                  min={0}
                  step={0.5}
                  {...field((strokeWidth: number) => ({ strokeWidth }))}
                />
                <BrushMenu brush={p.strokeBrush ?? null} onSet={(strokeBrush) => onSet({ strokeBrush })} />
              </div>
              {p.strokeBrush && p.strokeBrush !== "mixed" && (
                <BrushFields brush={p.strokeBrush} field={field} />
              )}
              {/* A brush draws its own ends and corners, and no dashes. */}
              {!p.strokeBrush && (
                <>
                  <div className="flex items-center gap-2">
                    <Segmented
                      label="Stroke ends"
                      options={CAPS}
                      value={p.strokeCap ?? "butt"}
                      onSet={(strokeCap) => onSet({ strokeCap })}
                    />
                    <Segmented
                      label="Stroke corners"
                      options={JOINS}
                      value={p.strokeJoin ?? "miter"}
                      onSet={(strokeJoin) => onSet({ strokeJoin })}
                    />
                  </div>
                  {/* 0 is a solid line: typing a dash or a gap starts dashing. */}
                  <div className="grid grid-cols-2 gap-1.5">
                    <NumberField
                      name="Dash"
                      label="Dash"
                      value={p.strokeDash ?? 0}
                      min={0}
                      step={1}
                      {...field((strokeDash: number) => ({ strokeDash }))}
                    />
                    <NumberField
                      name="Gap"
                      label="Gap"
                      value={p.strokeGap ?? 0}
                      min={0}
                      step={1}
                      {...field((strokeGap: number) => ({ strokeGap }))}
                    />
                  </div>
                </>
              )}
            </>
          )}
        </PaintSection>
      )}
    </div>
  );
}

const STACKS: { value: "none" | "row" | "column"; label: string; icon: React.ReactNode }[] = [
  { value: "none", label: "No auto layout", icon: <Ban /> },
  { value: "row", label: "Row", icon: <Columns3 /> },
  { value: "column", label: "Column", icon: <Rows3 /> },
];

const STACK_ALIGNS: Record<Stack["axis"], { value: StackAlign; label: string; icon: React.ReactNode }[]> = {
  row: [
    { value: "start", label: "Tops in line", icon: <AlignStartHorizontal /> },
    { value: "center", label: "Middles in line", icon: <AlignCenterHorizontal /> },
    { value: "end", label: "Bottoms in line", icon: <AlignEndHorizontal /> },
  ],
  column: [
    { value: "start", label: "Left edges in line", icon: <AlignStartVertical /> },
    { value: "center", label: "Centres in line", icon: <AlignCenterVertical /> },
    { value: "end", label: "Right edges in line", icon: <AlignEndVertical /> },
  ],
};

/** A chip that is on, off, or on for some of the selected layers. */
function OwnToggle({ label, on, onSet }: { label: string; on: boolean | "mixed"; onSet: (on: boolean) => void }) {
  return (
    <Button
      aria-label={`${label} only in this copy`}
      aria-pressed={on}
      className={`${FIELD} aria-pressed:bg-primary/12 aria-pressed:text-primary justify-start gap-1.5 px-2 font-normal`}
      onClick={() => onSet(on !== true)}
    >
      {on === true ? <Unlink className="size-3.5" /> : <Link className="size-3.5 opacity-60" />}
      {label}
    </Button>
  );
}

/** Illustrator's two everyday kinds of brush, and the taper at one end only. */
const BRUSHES: { label: string; brush: Brush | null }[] = [
  { label: "Plain", brush: null },
  { label: "Calligraphic", brush: { roundness: 0.2, angle: 45, start: 1, end: 1 } },
  { label: "Tapered", brush: { roundness: 1, angle: 0, start: 0, end: 0 } },
  { label: "Tapered start", brush: { roundness: 1, angle: 0, start: 0, end: 1 } },
  { label: "Tapered end", brush: { roundness: 1, angle: 0, start: 1, end: 0 } },
];

const sameBrush = (a: Brush | null, b: Brush | null) =>
  a === b ||
  (!!a && !!b && a.roundness === b.roundness && a.angle === b.angle && a.start === b.start && a.end === b.end);

function BrushMenu({ brush, onSet }: { brush: Brush | null | "mixed"; onSet: (brush: Brush | null) => void }) {
  const label =
    brush === "mixed" ? "Mixed" : (BRUSHES.find((preset) => sameBrush(preset.brush, brush))?.label ?? "Custom");
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button aria-label="Brush" className={`${FIELD} min-w-0 justify-between px-2 font-normal`}>
          <span className="truncate">{label}</span>
          <ChevronDown className="opacity-60" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-36">
        {BRUSHES.map((preset) => (
          <DropdownMenuItem key={preset.label} onSelect={() => onSet(preset.brush)}>
            {preset.label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function BrushFields({ brush, field }: { brush: Brush; field: FieldHandlers }) {
  const share = (key: "roundness" | "start" | "end", name: string, label: string, min: number) => (
    <NumberField
      name={name}
      label={label}
      value={brush[key] * 100}
      min={min}
      max={100}
      unit="%"
      {...field((percent: number) => ({ strokeBrush: { ...brush, [key]: percent / 100 } }))}
    />
  );
  return (
    <div className="grid grid-cols-2 gap-1.5">
      {share("roundness", "Nib roundness", "Nib", 1)}
      <NumberField
        name="Nib angle"
        label={<RotateCcw />}
        value={brush.angle}
        unit="°"
        {...field((angle: number) => ({ strokeBrush: { ...brush, angle } }))}
      />
      {share("start", "Start width", "Start", 0)}
      {share("end", "End width", "End", 0)}
    </div>
  );
}

/** "color-burn" as a menu says it: "Color burn". */
const blendLabel = (mode: BlendModeName) => mode[0].toUpperCase() + mode.slice(1).replace("-", " ");

/** The blend modes in Figma's and Photoshop's groups: darken, lighten, contrast, difference, colour. */
const BLEND_GROUPS: BlendModeName[][] = [
  ["normal"],
  ["darken", "multiply", "color-burn"],
  ["lighten", "screen", "color-dodge"],
  ["overlay", "soft-light", "hard-light"],
  ["difference", "exclusion"],
  ["hue", "saturation", "color", "luminosity"],
];

function BlendMenu({ mode, onSet }: { mode: BlendModeName | "mixed"; onSet: (mode: BlendModeName) => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button aria-label="Blend mode" className={`${FIELD} justify-between px-2 font-normal`}>
          <span className="truncate">{mode === "mixed" ? "Mixed" : blendLabel(mode)}</span>
          <ChevronDown className="opacity-60" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-36">
        {BLEND_GROUPS.map((group, i) => (
          <div key={group[0]}>
            {i > 0 && <DropdownMenuSeparator />}
            {group.map((m) => (
              <DropdownMenuItem key={m} onSelect={() => onSet(m)}>
                {blendLabel(m)}
              </DropdownMenuItem>
            ))}
          </div>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** A shadow added from the panel: soft, a little below, a quarter black. */
const NEW_SHADOW: Shadow = { x: 0, y: 4, blur: 8, color: [0, 0, 0, 64] };

/**
 * A drop shadow and a layer blur. The shadow's fields edit the one the
 * selected layers share; with several different shadows there is only a
 * button to remove them, or to give them all the same one.
 */
function EffectsSection({
  p,
  field,
  onSet,
}: {
  p: Properties;
  field: <T>(change: (value: T) => PropertyChange) => {
    onPreview: (value: T) => void;
    onCommit: () => void;
    onCancel: () => void;
    onSet: (value: T) => void;
  };
  onSet: (change: PropertyChange) => void;
}) {
  const shadow = p.shadow;
  const edit = <K extends keyof Shadow>(key: K) =>
    field((value: Shadow[K]) => ({ shadow: shadow && shadow !== "mixed" ? { ...shadow, [key]: value } : null }));
  const action =
    shadow === null || shadow === "mixed" ? (
      <Button size="icon-xs" aria-label="Add shadow" onClick={() => onSet({ shadow: NEW_SHADOW })}>
        <Plus />
      </Button>
    ) : (
      <Button size="icon-xs" aria-label="Remove shadow" onClick={() => onSet({ shadow: null })}>
        <Minus />
      </Button>
    );
  return (
    <Section title="Effects" action={action}>
      {shadow === "mixed" && <p className="text-label text-muted-foreground">Different shadows</p>}
      {shadow && shadow !== "mixed" && (
        <>
          <ColorFields name="Shadow" color={shadow.color} {...edit("color")} />
          <div className="grid grid-cols-3 gap-1.5">
            <NumberField name="Shadow X" label={<MoveHorizontal />} value={shadow.x} {...edit("x")} />
            <NumberField name="Shadow Y" label={<MoveVertical />} value={shadow.y} {...edit("y")} />
            <NumberField name="Shadow blur" label={<Droplet />} value={shadow.blur} min={0} {...edit("blur")} />
          </div>
        </>
      )}
      <div className="grid grid-cols-2 gap-1.5">
        <NumberField
          name="Layer blur"
          label="Blur"
          value={p.blur}
          min={0}
          {...field((blur: number) => ({ blur }))}
        />
      </div>
    </Section>
  );
}

const CORNER_NAMES = ["Top-left radius", "Top-right radius", "Bottom-right radius", "Bottom-left radius"];
const CORNER_LABELS = ["TL", "TR", "BR", "BL"];

/** What a shape kept from how it was drawn: a rectangle's corners, a polygon's sides, a star's points. */
function ShapeSection({
  p,
  field,
}: {
  p: Properties;
  field: <T>(change: (value: T) => PropertyChange) => {
    onPreview: (value: T) => void;
    onCommit: () => void;
    onCancel: () => void;
    onSet: (value: T) => void;
  };
}) {
  // Per viewer, like the panel's other view state: whether the corners show one by one.
  const [eachCorner, setEachCorner] = useState(false);
  const { corners, sides, starPoints, starInner } = p;
  if (!corners && sides === undefined && starPoints === undefined) return null;
  const allSame = corners?.every((r) => r === corners[0]) && corners[0] !== "mixed";
  return (
    <Section
      title="Shape"
      action={
        corners && (
          <IconButton
            label={eachCorner ? "One radius for all corners" : "Each corner its own radius"}
            icon={<Scan />}
            active={eachCorner}
            onClick={() => setEachCorner(!eachCorner)}
          />
        )
      }
    >
      <div className="grid grid-cols-2 gap-1.5">
        {corners && !eachCorner && (
          <NumberField
            name="Corner radius"
            label={<SquareRoundCorner />}
            value={allSame ? corners[0] : "mixed"}
            min={0}
            {...field((cornerRadius: number) => ({ cornerRadius }))}
          />
        )}
        {corners &&
          eachCorner &&
          corners.map((radius, corner) => (
            <NumberField
              key={corner}
              name={CORNER_NAMES[corner]}
              label={CORNER_LABELS[corner]}
              value={radius}
              min={0}
              {...field((r: number) => ({ cornerRadius: { corner, radius: r } }))}
            />
          ))}
        {sides !== undefined && (
          <NumberField
            name="Sides"
            label="Sides"
            value={sides}
            min={3}
            max={100}
            step={1}
            precision={0}
            {...field((n: number) => ({ sides: n }))}
          />
        )}
        {starPoints !== undefined && (
          <NumberField
            name="Points"
            label="Points"
            value={starPoints}
            min={3}
            max={100}
            step={1}
            precision={0}
            {...field((n: number) => ({ starPoints: n }))}
          />
        )}
        {starInner !== undefined && (
          <NumberField
            name="Inner radius"
            label="Inner"
            value={starInner === "mixed" ? "mixed" : starInner * 100}
            unit="%"
            min={0}
            max={100}
            precision={0}
            {...field((percent: number) => ({ starInner: percent / 100 }))}
          />
        )}
      </div>
    </Section>
  );
}

function Section({
  title,
  action,
  children,
}: {
  title: string;
  action?: React.ReactNode;
  children?: React.ReactNode;
}) {
  return (
    <section className="border-t px-3 pt-2 pb-3 first:border-t-0 first:pt-0">
      <div className="flex h-7 items-center">
        <h3 className="text-label text-muted-foreground font-semibold">{title}</h3>
        {action && <div className="-mr-1.5 ml-auto">{action}</div>}
      </div>
      {children && <div className="flex flex-col gap-1.5">{children}</div>}
    </section>
  );
}

/**
 * The fill: a colour, a gradient, or none, with a switch between them.
 * Changing the type keeps what it can — a colour fades out into a
 * gradient, a gradient's first colour stays when it is made solid.
 */
function FillSection({
  fill,
  onPreview,
  onCommit,
  onCancel,
  onSet,
}: PropertyActions & { fill: Rgba | GradientFill | null | Mixed }) {
  const action =
    fill === null ? (
      <Button size="icon-xs" aria-label="Add fill" onClick={() => onSet({ fill: NEW_FILL })}>
        <Plus />
      </Button>
    ) : (
      <Button size="icon-xs" aria-label="Remove fill" onClick={() => onSet({ fill: null })}>
        <Minus />
      </Button>
    );
  if (fill === null) return <Section title="Fill" action={action} />;
  const kind: FillKind | Mixed = fill === "mixed" ? "mixed" : isRgba(fill) ? "solid" : fill.kind;
  const change = <T,>(make: (value: T) => PropertyChange) => ({
    onPreview: (value: T) => onPreview(make(value)),
    onCommit,
    onCancel,
    onSet: (value: T) => onSet(make(value)),
  });
  return (
    <Section title="Fill" action={action}>
      <Segmented label="Fill type" options={FILL_KINDS} value={kind} onSet={(fillKind) => onSet({ fillKind })} />
      {fill === "mixed" || isRgba(fill) ? (
        <ColorFields name="Fill" color={fill} {...change((color: Rgba) => ({ fill: color }))} />
      ) : (
        <>
          <div
            aria-hidden
            className="bg-checker h-3 overflow-hidden rounded-sm border"
          >
            <div className="size-full" style={{ background: previewCss(fill) }} />
          </div>
          {fill.kind === "linear" && (
            <div className="grid grid-cols-2 gap-1.5">
              <NumberField
                name="Gradient angle"
                label={<RotateCcw />}
                value={fill.angle}
                unit="°"
                {...change((fillAngle: number) => ({ fillAngle }))}
              />
            </div>
          )}
          {fill.stops.map((stop, index) => (
            // Stops keep their order — an offset stays between its
            // neighbours' — so the index names one for as long as it lives.
            <div key={index} className="flex gap-1.5">
              <HexField
                name={`Stop ${index + 1} hex`}
                color={stop.color}
                className="min-w-0 flex-1"
                leading={
                  <ColorPicker
                    name={`Stop ${index + 1}`}
                    color={stop.color}
                    {...change((color: Rgba) => ({ fillStopColor: { index, color } }))}
                  />
                }
                onSet={(rgb) => onSet({ fillStopColor: { index, color: [...rgb, stop.color[3]] } })}
              />
              <NumberField
                name={`Stop ${index + 1} position`}
                label={<span className="text-muted-foreground">@</span>}
                value={stop.offset * 100}
                unit="%"
                min={0}
                max={100}
                precision={0}
                className="w-[4.5rem]"
                {...change((percent: number) => ({ fillStopOffset: { index, offset: percent / 100 } }))}
              />
              {fill.stops.length > 2 && (
                <Button size="icon-xs" aria-label={`Remove stop ${index + 1}`} onClick={() => onSet({ removeFillStop: index })}>
                  <Minus />
                </Button>
              )}
            </div>
          ))}
          <Button size="xs" className="w-fit" aria-label="Add stop" onClick={() => onSet({ addFillStop: true })}>
            <Plus />
            Add stop
          </Button>
        </>
      )}
    </Section>
  );
}

/** A gradient's stops, left to right, as CSS draws them: the bar over the stop rows. */
function previewCss(gradient: GradientFill): string {
  const stops = gradient.stops.map((stop) => `${toCss(stop.color)} ${stop.offset * 100}%`);
  return `linear-gradient(to right, ${stops.join(", ")})`;
}

/** A colour's swatch with its picker, hex digits and alpha. */
function ColorFields({
  name,
  color,
  onPreview,
  onCommit,
  onCancel,
  onSet,
}: {
  name: string;
  color: Rgba | Mixed;
  onPreview: (color: Rgba) => void;
  onCommit: () => void;
  onCancel: () => void;
  onSet: (color: Rgba) => void;
}) {
  // Alpha is edited in percent; the colour keeps its bytes.
  const alpha = isRgba(color) ? (color[3] / 255) * 100 : "mixed";
  const withAlpha = (percent: number): Rgba | null =>
    isRgba(color) ? [color[0], color[1], color[2], Math.round((percent / 100) * 255)] : null;
  return (
    <div className="flex gap-1.5">
      <HexField
        name={`${name} hex`}
        color={color}
        className="flex-1"
        leading={
          <ColorPicker
            name={name}
            color={color}
            onPreview={onPreview}
            onCommit={onCommit}
            onCancel={onCancel}
            onSet={onSet}
          />
        }
        onSet={(rgb) => onSet([...rgb, isRgba(color) ? color[3] : 255])}
      />
      <NumberField
        name={`${name} alpha`}
        label={<span className="bg-checker size-3 rounded-[2px]" />}
        value={alpha}
        unit="%"
        min={0}
        max={100}
        precision={0}
        className="w-[4.5rem]"
        onPreview={(percent) => {
          const next = withAlpha(percent);
          if (next) onPreview(next);
        }}
        onCommit={onCommit}
        onCancel={onCancel}
        onSet={(percent) => {
          const next = withAlpha(percent);
          if (next) onSet(next);
        }}
      />
    </div>
  );
}

/**
 * A stroke: its colour with a picker, hex digits and alpha, and a button
 * that adds or removes it. `color` is null when there is none.
 */
function PaintSection({
  title,
  color,
  onAdd,
  onRemove,
  onPreview,
  onCommit,
  onCancel,
  onSet,
  children,
}: {
  title: string;
  color: Rgba | null | Mixed;
  onAdd: () => void;
  onRemove: () => void;
  onPreview: (color: Rgba) => void;
  onCommit: () => void;
  onCancel: () => void;
  onSet: (color: Rgba) => void;
  children?: React.ReactNode;
}) {
  const lower = title.toLowerCase();
  const action =
    color === null ? (
      <Button size="icon-xs" aria-label={`Add ${lower}`} onClick={onAdd}>
        <Plus />
      </Button>
    ) : (
      <Button size="icon-xs" aria-label={`Remove ${lower}`} onClick={onRemove}>
        <Minus />
      </Button>
    );
  if (color === null) return <Section title={title} action={action} />;
  return (
    <Section title={title} action={action}>
      <ColorFields
        name={title}
        color={color}
        onPreview={onPreview}
        onCommit={onCommit}
        onCancel={onCancel}
        onSet={onSet}
      />
      {children}
    </Section>
  );
}

/**
 * The families on offer. Picking one the fonts for have not arrived yet is
 * fine: the core reports the characters it cannot set, and they are
 * fetched.
 */
/**
 * The artboard, with nothing selected: its size typed, scrubbed or picked
 * from a preset. A scrub sets the size once, when it ends, so it is one
 * undo step.
 */
function ArtboardSection({
  artboard,
  onArtboard,
  onRename,
}: {
  artboard: { id: string; name: string; width: number; height: number };
  onArtboard: (width: number, height: number) => void;
  onRename: (id: string, name: string) => void;
}) {
  const pending = useRef<{ width: number; height: number } | null>(null);
  const side = (key: "width" | "height") => ({
    onPreview: (value: number) => {
      pending.current = { ...artboard, [key]: value };
    },
    onCommit: () => {
      if (pending.current) onArtboard(pending.current.width, pending.current.height);
      pending.current = null;
    },
    onCancel: () => {
      pending.current = null;
    },
    onSet: (value: number) => {
      const next = { ...artboard, [key]: value };
      onArtboard(next.width, next.height);
    },
  });
  return (
    <Section title="Artboard">
      <input
        // A new artboard, a fresh field: what it shows comes from the core.
        key={`${artboard.id} ${artboard.name}`}
        aria-label="Artboard name"
        defaultValue={artboard.name}
        className={`${FIELD} w-full px-2`}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            event.currentTarget.value = artboard.name;
            event.currentTarget.blur();
          }
        }}
        onBlur={(event) => {
          const name = event.currentTarget.value.trim();
          if (name && name !== artboard.name) onRename(artboard.id, name);
        }}
      />
      <div className="grid grid-cols-2 gap-1.5">
        <NumberField name="Artboard width" label="W" value={artboard.width} min={1} precision={0} {...side("width")} />
        <NumberField
          name="Artboard height"
          label="H"
          value={artboard.height}
          min={1}
          precision={0}
          {...side("height")}
        />
      </div>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button
            type="button"
            aria-label="Artboard presets"
            className={`${FIELD} hover:bg-muted w-full justify-between px-2 outline-none`}
          >
            <span className="text-muted-foreground">Presets</span>
            <ChevronDown className="text-muted-foreground size-3" />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="w-(--radix-dropdown-menu-trigger-width)">
          {ARTBOARD_PRESETS.map((preset) => (
            <DropdownMenuItem key={preset.label} onSelect={() => onArtboard(preset.width, preset.height)}>
              {preset.label}
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>
    </Section>
  );
}

function FamilyMenu({
  family,
  fonts,
  onAddFont,
  onSet,
}: {
  family: string | Mixed;
  fonts: string[];
  onAddFont: () => void;
  onSet: (family: string) => void;
}) {
  const names = [...FAMILY_NAMES, ...fonts.filter((name) => !(FAMILY_NAMES as readonly string[]).includes(name))];
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label="Font family"
          className={`${FIELD} hover:bg-muted w-full justify-between px-2 outline-none`}
        >
          <span className={family === "mixed" ? "text-muted-foreground" : ""}>
            {family === "mixed" ? "Mixed" : family || "No font"}
          </span>
          <ChevronDown className="text-muted-foreground size-3" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-(--radix-dropdown-menu-trigger-width)">
        {names.map((name) => (
          <DropdownMenuItem key={name} onSelect={() => onSet(name)} style={{ fontFamily: `"${name}"` }}>
            {name}
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        {/* Kept in the document, so it opens the same anywhere. */}
        <DropdownMenuItem onSelect={onAddFont}>Add a font…</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

type Option<T> = { value: T; label: string; icon: React.ReactNode };

const TEXT_ALIGNS: readonly Option<TextAlign>[] = [
  { value: "left", label: "Align text left", icon: <TextAlignStart /> },
  { value: "center", label: "Centre text", icon: <TextAlignCenter /> },
  { value: "right", label: "Align text right", icon: <TextAlignEnd /> },
];

const BOX_KINDS: readonly Option<"auto" | "fixed">[] = [
  { value: "auto", label: "Auto width", icon: <MoveHorizontal /> },
  { value: "fixed", label: "Fixed width, lines wrap", icon: <WrapText /> },
];

const FILL_KINDS: readonly Option<FillKind>[] = [
  { value: "solid", label: "Solid fill", icon: <FillKindIcon kind="solid" /> },
  { value: "linear", label: "Linear gradient", icon: <FillKindIcon kind="linear" /> },
  { value: "radial", label: "Radial gradient", icon: <FillKindIcon kind="radial" /> },
];

const CAPS: readonly Option<StrokeCap>[] = [
  { value: "butt", label: "Flat ends", icon: <CapIcon cap="butt" /> },
  { value: "round", label: "Round ends", icon: <CapIcon cap="round" /> },
  { value: "square", label: "Square ends", icon: <CapIcon cap="square" /> },
];

const JOINS: readonly Option<StrokeJoin>[] = [
  { value: "miter", label: "Sharp corners", icon: <JoinIcon join="miter" /> },
  { value: "round", label: "Round corners", icon: <JoinIcon join="round" /> },
  { value: "bevel", label: "Bevelled corners", icon: <JoinIcon join="bevel" /> },
];

/** A few icon buttons of which one is on, or none for a mixed selection. */
function Segmented<T extends string>({
  label,
  options,
  value,
  onSet,
}: {
  label: string;
  options: readonly Option<T>[];
  value: T | Mixed;
  onSet: (value: T) => void;
}) {
  return (
    <div role="group" aria-label={label} className="bg-muted/70 flex w-fit gap-0.5 rounded-md p-0.5">
      {options.map((option) => (
        <Button
          key={option.value}
          size="icon-xs"
          aria-label={option.label}
          aria-pressed={value === option.value}
          className="aria-pressed:bg-background aria-pressed:shadow-xs size-5"
          onClick={() => onSet(option.value)}
        >
          {option.icon}
        </Button>
      ))}
    </div>
  );
}

/** A square in one tone, in bands, or in rings: solid, linear, radial. */
function FillKindIcon({ kind }: { kind: FillKind }) {
  return (
    <svg viewBox="0 0 12 12" fill="currentColor">
      {kind === "solid" && <rect x="2" y="2" width="8" height="8" rx="1.5" />}
      {kind === "linear" &&
        [1, 0.55, 0.2].map((opacity, i) => (
          <rect key={i} x={2 + (i * 8) / 3} y="2" width={8 / 3} height="8" opacity={opacity} />
        ))}
      {kind === "radial" &&
        [
          [4.5, 0.2],
          [3, 0.55],
          [1.5, 1],
        ].map(([r, opacity]) => <circle key={r} cx="6" cy="6" r={r} opacity={opacity} />)}
    </svg>
  );
}

/** A thick line stopping at a thin mark: the cap draws itself past it, or not. */
function CapIcon({ cap }: { cap: StrokeCap }) {
  return (
    <svg viewBox="0 0 12 12" fill="none" stroke="currentColor">
      <path d="M1 6h6" strokeWidth={4} strokeLinecap={cap} />
      <path d="M7 1.5v9" strokeWidth={0.75} opacity={0.55} />
    </svg>
  );
}

/** A thick corner drawn with the join it stands for. */
function JoinIcon({ join }: { join: StrokeJoin }) {
  return (
    <svg viewBox="0 0 12 12" fill="none" stroke="currentColor">
      <path d="M2.5 11V3.5H11" strokeWidth={3} strokeLinejoin={join} />
    </svg>
  );
}

/**
 * What can be made of the selected paths. The offset is typed first and
 * applied by its button, as in Illustrator's dialog; it is kept from one
 * selection to the next.
 */
function PathSection({ onOffset, onOutlineStroke, onJoin }: Pick<ArrangeActions, "onOffset" | "onOutlineStroke" | "onJoin">) {
  const [distance, setDistance] = useState(offsetDistance);
  const change = (value: number) => {
    offsetDistance = value;
    setDistance(value);
  };
  const beforeScrub = useRef(distance);
  return (
    <Section title="Path">
      <div className="grid grid-cols-2 gap-1.5">
        <NumberField
          name="Offset"
          label="Offset"
          value={distance}
          onPreview={change}
          onCommit={() => {
            beforeScrub.current = distance;
          }}
          onCancel={() => change(beforeScrub.current)}
          onSet={(value) => {
            beforeScrub.current = value;
            change(value);
          }}
        />
        <div className="flex items-center gap-1 [&_svg]:size-3.5!">
          <IconButton size="icon-xs" label="Offset path" icon={<SquareSquare />} onClick={() => onOffset(distance)} />
          <IconButton
            size="icon-xs"
            label="Outline stroke"
            icon={<OutlineStrokeIcon />}
            command="path.outlineStroke"
            onClick={onOutlineStroke}
          />
          <IconButton size="icon-xs" label="Join" icon={<Spline />} command="path.join" onClick={onJoin} />
        </div>
      </div>
    </Section>
  );
}

let offsetDistance = 10;

/** A line, and the shape its stroke draws. */
function OutlineStrokeIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinejoin="round" strokeLinecap="round">
      <path d="M3.5 15.5l12-12 5 5-12 12z" />
      <path d="M8 16l8-8" strokeDasharray="0.1 3.6" />
    </svg>
  );
}

/** Three lines of growing weight: the usual sign for stroke width. */
function StrokeWidthIcon() {
  return (
    <svg viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeLinecap="round">
      <path d="M2 2.5h8" strokeWidth={1} />
      <path d="M2 6h8" strokeWidth={1.6} />
      <path d="M2 9.75h8" strokeWidth={2.3} />
    </svg>
  );
}

function EmptyState() {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 px-6 pb-12 text-center">
      <div className="bg-muted text-muted-foreground mb-1 grid size-9 place-items-center rounded-lg">
        <SlidersHorizontal className="size-4" />
      </div>
      <p className="font-medium">Nothing selected</p>
      <p className="text-muted-foreground leading-relaxed">
        Select a layer to change its position, size and colours.
      </p>
    </div>
  );
}
