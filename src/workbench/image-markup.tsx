'use client';

/**
 * Drawing on an image of the message that is being written: a pen, shapes and
 * an eraser, in any colour and thickness. Saving puts the marked image in the
 * place of the one that was opened.
 *
 * One finger, or the mouse, draws. Two fingers and the wheel zoom and move the
 * image, as they do in the viewer below (`zoom-pan.ts`).
 */
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from 'react';

import { ArrowLeft, Circle, Eraser, Minus, MoveUpRight, PenLine, Redo2, Shapes, Square, Undo2, type LucideIcon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Panel } from '@/components/ui/panel';
import { Spinner } from '@/components/ui/spinner';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { useBackCloses } from '@/hooks/use-back-closes';
import { cn } from '@/lib/utils';
import { attachmentSrc } from '@/workbench/attachment-store';
import { imageFile } from '@/workbench/image-file';
import { TransformLayer } from '@/workbench/image-viewer';
import { canvasFor, drawMark, fitCanvas, isDrawn, isStroke, markedFile, type Mark, type Shape, type Tool } from '@/workbench/markup';
import type { ImagePayload } from '@/workbench/protocol';
import { SizeSlider } from '@/workbench/size-slider';
import { readAndKeep } from '@/workbench/use-session';
import { NO_TRANSFORM, useZoomPan, type Point, type Size } from '@/workbench/zoom-pan';

/** The longest side of the canvas that is drawn on. The saved image has its own. */
const LONGEST_ON_SCREEN = 2048;

const MAX_SCALE = 8;

/** How far outside the image, in screen pixels, a line can start. */
const MARGIN = 24;

/** A line younger than this when a second finger lands was the start of a pinch. */
const PINCH_WITHIN_MS = 300;

const THINNEST = 2;
const THICKEST = 48;

/** The slider's 0 to 100 as screen pixels. Each step is a share of the last, since thin lines differ more to the eye. */
const thicknessAt = (level: number) => THINNEST * (THICKEST / THINNEST) ** (level / 100);

const SHAPES: { shape: Shape; label: string; icon: LucideIcon }[] = [
  { shape: 'arrow', label: 'Arrow', icon: MoveUpRight },
  { shape: 'line', label: 'Line', icon: Minus },
  { shape: 'rectangle', label: 'Rectangle', icon: Square },
  { shape: 'ellipse', label: 'Ellipse', icon: Circle },
];

/** The colours of the pen, which are the same in every theme: they end up in the image. */
const COLOURS = [
  { name: 'White', value: '#ffffff' },
  { name: 'Black', value: '#000000' },
  { name: 'Grey', value: '#8e8e93' },
  { name: 'Red', value: '#ff3b30' },
  { name: 'Orange', value: '#ff9500' },
  { name: 'Yellow', value: '#ffcc00' },
  { name: 'Green', value: '#34c759' },
  { name: 'Blue', value: '#0a84ff' },
  { name: 'Purple', value: '#af52de' },
];
const RED = '#ff3b30';

const RAINBOW = 'conic-gradient(#ff3b30, #ff9500, #ffcc00, #34c759, #0a84ff, #af52de, #ff3b30)';

const ROUND = 'size-11 rounded-full bg-white/15 hover:bg-white/25';

/** An image that is ready to be drawn on. */
interface Loaded {
  image: HTMLImageElement;
  size: Size;
  /** What kind of file it is. */
  type: string;
}

/** The image's bytes, decoded. They are fetched, because a canvas gives nothing back after an image from another address. */
function useLoaded(shown: ImagePayload): { loaded: Loaded | null; failed: string | null } {
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  // The image as it was opened. Saving replaces it while this is still on screen.
  const opened = useRef(shown);

  useEffect(() => {
    let live = true;
    let url: string | null = null;
    void (async () => {
      try {
        const file = await imageFile({ src: attachmentSrc(opened.current), alt: opened.current.alt });
        if (!live) return;
        url = URL.createObjectURL(file);
        const image = new Image();
        image.src = url;
        await image.decode();
        const size = { width: image.naturalWidth, height: image.naturalHeight };
        if (!size.width || !size.height) throw new Error('The image has no size');
        if (live) setLoaded({ image, size, type: file.type });
      } catch (error) {
        if (live) setFailed(error instanceof Error ? error.message : String(error));
      }
    })();
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, []);

  return { loaded, failed };
}

/** Which tool draws: the pen, one of the shapes, or the eraser. */
function Tools({ tool, onTool }: { tool: Tool; onTool: (tool: Tool) => void }) {
  const shape = SHAPES.find((one) => one.shape === tool);
  const ShapeIcon = shape?.icon ?? Shapes;
  const taken = (is: boolean) => cn('size-11 rounded-full', is && 'bg-white/25 hover:bg-white/25');
  return (
    <div role="toolbar" aria-label="Tools" className="flex gap-1 rounded-full bg-white/15 p-1">
      <Button variant="media" mode="icon" size="none" aria-label="Pen" aria-pressed={tool === 'pen'} data-testid="markup-pen"
        className={taken(tool === 'pen')} onClick={() => onTool('pen')}>
        <PenLine className="size-5" />
      </Button>
      {/* Not modal, so that the image can be drawn on while the menu is still closing. */}
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button variant="media" mode="icon" size="none" aria-label={shape ? `Shapes: ${shape.label}` : 'Shapes'} aria-pressed={Boolean(shape)}
            data-testid="markup-shapes" className={taken(Boolean(shape))}>
            <ShapeIcon className="size-5" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="center" className="w-40">
          <DropdownMenuRadioGroup value={tool} onValueChange={(next) => onTool(next as Shape)}>
            {SHAPES.map(({ shape: value, label, icon: Icon }) => (
              <DropdownMenuRadioItem key={value} value={value} data-testid={`markup-${value}`}>
                <Icon className="mr-2 size-4" aria-hidden /> {label}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <Button variant="media" mode="icon" size="none" aria-label="Eraser" aria-pressed={tool === 'eraser'} data-testid="markup-eraser"
        className={taken(tool === 'eraser')} onClick={() => onTool('eraser')}>
        <Eraser className="size-5" />
      </Button>
    </div>
  );
}

/** A colour is taken when its ring is lit. */
const SWATCH = 'flex size-8 items-center justify-center rounded-full ring-offset-2 ring-offset-black';

function Colours({ colour, onColour }: { colour: string; onColour: (colour: string) => void }) {
  const custom = !COLOURS.some(({ value }) => value === colour);
  return (
    <div className="flex min-w-0 flex-1 items-center overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
      <label className="flex size-11 shrink-0 cursor-pointer items-center justify-center" data-testid="markup-custom-colour">
        <input type="color" aria-label="Custom colour" className="peer sr-only" value={colour} onChange={(event) => onColour(event.target.value)} />
        <span className={cn(SWATCH, 'peer-focus-visible:ring-2 peer-focus-visible:ring-ring', custom && 'ring-2 ring-info')} style={{ background: RAINBOW }}>
          <span className="size-5 rounded-full border-2 border-black" style={{ background: custom ? colour : 'transparent' }} />
        </span>
      </label>
      <ToggleGroup type="single" variant="media" size="none" aria-label="Colour" className="gap-0" value={colour} onValueChange={onColour}>
        {COLOURS.map(({ name, value }) => (
          <ToggleGroupItem key={value} value={value} aria-label={name} data-testid={`markup-${name.toLowerCase()}`}
            className="group size-11 shrink-0 rounded-full hover:bg-transparent data-[state=on]:bg-transparent">
            <span className={cn(SWATCH, 'border border-white/40 ring-info group-data-[state=on]:ring-2')} style={{ background: value }} />
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </div>
  );
}

export function ImageMarkup({ image, onSave, onClose }: {
  image: ImagePayload;
  /** Takes the marked image, which the app has stored by then. */
  onSave: (marked: ImagePayload) => void;
  onClose: () => void;
}) {
  const { loaded, failed } = useLoaded(image);
  const [transform, setTransform] = useState(NO_TRANSFORM);
  const [tool, setTool] = useState<Tool>('pen');
  const [colour, setColour] = useState(RED);
  /** Where the slider stands, for what draws and for what erases. */
  const [levels, setLevels] = useState({ draw: 35, erase: 80 });
  const [marks, setMarks] = useState<Mark[]>([]);
  const [undone, setUndone] = useState<Mark[]>([]);
  const [asking, setAsking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  /** Set once there is nothing left to lose, so that Back asks nothing. */
  const settled = useRef(false);

  const erases = tool === 'eraser';
  const level = erases ? levels.erase : levels.draw;
  const thickness = thicknessAt(level);

  const leave = useBackCloses(() => {
    if (marks.length > 0 && !settled.current) {
      setAsking(true);
      return false;
    }
    settled.current = true;
    onClose();
    return true;
  });

  const { viewportRef, handlers } = useZoomPan({ transform, onChange: setTransform, minScale: 1, maxScale: MAX_SCALE, drags: false });

  const canvas = useRef<HTMLCanvasElement>(null);
  /** The finished marks, so that a line being drawn costs only itself. */
  const finished = useRef<ReturnType<typeof canvasFor> | null>(null);
  const down = useRef(new Set<number>());
  const drawing = useRef<{ pointer: number; since: number; mark: Mark } | null>(null);

  const paint = useCallback(() => {
    const draw = canvas.current?.getContext('2d');
    if (!draw || !loaded || !finished.current) return;
    const { width, height } = loaded.size;
    draw.clearRect(0, 0, width, height);
    draw.drawImage(finished.current.canvas, 0, 0, width, height);
    if (drawing.current) drawMark(draw, drawing.current.mark);
  }, [loaded]);

  useLayoutEffect(() => {
    if (!loaded || !canvas.current) return;
    fitCanvas(canvas.current, loaded.size, LONGEST_ON_SCREEN);
    finished.current = canvasFor(loaded.size, LONGEST_ON_SCREEN);
  }, [loaded]);

  useLayoutEffect(() => {
    if (!loaded || !finished.current) return;
    const { draw } = finished.current;
    draw.clearRect(0, 0, loaded.size.width, loaded.size.height);
    marks.forEach((mark) => drawMark(draw, mark));
    paint();
  }, [loaded, marks, paint]);

  /** Where on the image a pointer is, and how many screen pixels one of the image's takes up. */
  const place = (at: { clientX: number; clientY: number }): { point: Point; pixel: number } | null => {
    const box = canvas.current?.getBoundingClientRect();
    if (!box || !loaded) return null;
    const { width, height } = loaded.size;
    const pixel = Math.min(box.width / width, box.height / height);
    if (!pixel) return null;
    return {
      point: {
        x: (at.clientX - box.left - (box.width - width * pixel) / 2) / pixel,
        y: (at.clientY - box.top - (box.height - height * pixel) / 2) / pixel,
      },
      pixel,
    };
  };

  const start = (event: ReactPointerEvent<HTMLDivElement>) => {
    const at = place(event);
    // The eraser has nothing to do on an image without marks.
    if (!at || !loaded || saving || (erases && marks.length === 0)) return;
    const { point: { x, y }, pixel } = at;
    if (Math.max(-x, x - loaded.size.width, -y, y - loaded.size.height) * pixel > MARGIN) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    drawing.current = {
      pointer: event.pointerId,
      since: event.timeStamp,
      mark: { tool, color: colour, width: thickness / pixel, points: [at.point] },
    };
    paint();
  };

  const finish = (keep: boolean) => {
    const mark = drawing.current?.mark;
    drawing.current = null;
    if (!mark || !keep || !isDrawn(mark)) return paint();
    setMarks((was) => [...was, mark]);
    setUndone([]);
  };

  const lift = (event: ReactPointerEvent<HTMLDivElement>, keep: boolean) => {
    down.current.delete(event.pointerId);
    if (drawing.current?.pointer === event.pointerId) finish(keep);
  };

  const undo = () => {
    const last = marks[marks.length - 1];
    if (!last || drawing.current) return;
    setMarks(marks.slice(0, -1));
    setUndone([...undone, last]);
  };
  const redo = () => {
    const last = undone[undone.length - 1];
    if (!last || drawing.current) return;
    setUndone(undone.slice(0, -1));
    setMarks([...marks, last]);
  };

  const onKeyDown = (event: ReactKeyboardEvent) => {
    // The viewer below steps to another image on the arrow keys.
    event.stopPropagation();
    if (asking || saving || event.altKey || !(event.ctrlKey || event.metaKey)) return;
    const key = event.key.toLowerCase();
    if (key !== 'z' && key !== 'y') return;
    event.preventDefault();
    if (key === 'y' || event.shiftKey) redo();
    else undo();
  };

  const save = async () => {
    if (!loaded) return;
    setSaving(true);
    setRefused(null);
    try {
      const kept = await readAndKeep(await markedFile(loaded.image, marks, image.alt, loaded.type));
      // Closed without saving while the image was on its way.
      if (settled.current) return;
      settled.current = true;
      onSave(kept);
      leave();
    } catch (error) {
      setRefused(error instanceof Error ? error.message : String(error));
      setSaving(false);
    }
  };

  const problem = failed ? `Couldn't load the image. ${failed}` : refused && `Couldn't save the image. ${refused}`;

  return (
    <Dialog open onOpenChange={(open) => { if (!open) leave(); }}>
      <DialogContent shape="screen" still hideClose overlayClassName="bg-black" aria-describedby={undefined} data-testid="image-markup"
        className="flex h-full w-full flex-col gap-3 py-3 text-white" onKeyDown={onKeyDown}>
        <DialogTitle className="sr-only">Markup</DialogTitle>
        <div className="flex items-center justify-between gap-2 px-3 sm:px-6">
          <Button variant="media" mode="icon" size="none" aria-label="Back" data-testid="markup-back" className={ROUND} onClick={leave}>
            <ArrowLeft className="size-5" />
          </Button>
          <Tools tool={tool} onTool={setTool} />
          <Button variant="media" size="none" data-testid="markup-save" className="h-11 min-w-20 rounded-full bg-white/15 px-5 hover:bg-white/25"
            disabled={marks.length === 0 || saving} onClick={() => void save()}>
            {saving ? <Spinner /> : 'Save'}
          </Button>
        </div>

        <div className="relative flex min-h-0 flex-1">
          <div
            ref={viewportRef}
            data-testid="markup-viewport"
            className="relative min-h-0 min-w-0 flex-1 cursor-crosshair touch-none select-none overflow-hidden"
            onPointerDown={(event) => {
              handlers.onPointerDown(event);
              if (event.button !== 0) return;
              down.current.add(event.pointerId);
              if (down.current.size === 1) start(event);
              else if (drawing.current) finish(event.timeStamp - drawing.current.since > PINCH_WITHIN_MS);
            }}
            onPointerMove={(event) => {
              handlers.onPointerMove(event);
              const now = drawing.current;
              if (now?.pointer !== event.pointerId) return;
              // Every place the pointer has been since the last frame, so that a quick curve stays round.
              const passed = event.nativeEvent.getCoalescedEvents?.() ?? [];
              const points = (passed.length > 0 ? passed : [event]).flatMap((at) => place(at)?.point ?? []);
              if (isStroke(now.mark.tool)) now.mark.points.push(...points);
              else now.mark.points = [now.mark.points[0]!, ...points.slice(-1)];
              paint();
            }}
            onPointerUp={(event) => { handlers.onPointerUp(event); lift(event, true); }}
            onPointerCancel={(event) => { handlers.onPointerCancel(event); lift(event, false); }}
          >
            {loaded ? (
              <TransformLayer transform={transform} testId="markup-transform">
                {/* eslint-disable-next-line @next/next/no-img-element */}
                <img src={loaded.image.src} alt={image.alt} draggable={false} className="absolute inset-0 size-full object-contain" />
                <canvas ref={canvas} data-testid="markup-canvas" data-marks={marks.length} className="absolute inset-0 size-full object-contain" />
              </TransformLayer>
            ) : !failed && (
              <div className="flex h-full items-center justify-center"><Spinner label="Loading image…" /></div>
            )}
          </div>
          {/* Over the image's edge, and beside the viewport rather than in it, so that sliding draws nothing. */}
          <SizeSlider
            label={erases ? 'Eraser size' : 'Line thickness'}
            level={level}
            size={thickness}
            colour={erases ? null : colour}
            onLevel={(next) => setLevels((was) => (erases ? { ...was, erase: next } : { ...was, draw: next }))}
          />
        </div>

        {problem && (
          <Panel asChild tone="danger" className="mx-3 text-xs text-danger sm:mx-6">
            <p role="alert" data-testid="markup-error">{problem}</p>
          </Panel>
        )}
        <div className="mx-auto flex w-full max-w-2xl items-center gap-2 px-3">
          <Colours colour={colour} onColour={(next) => { setColour(next); if (erases) setTool('pen'); }} />
          <Button variant="media" mode="icon" size="none" aria-label="Undo" data-testid="markup-undo" className={ROUND} disabled={marks.length === 0 || saving} onClick={undo}>
            <Undo2 className="size-5" />
          </Button>
          <Button variant="media" mode="icon" size="none" aria-label="Redo" data-testid="markup-redo" className={ROUND} disabled={undone.length === 0 || saving} onClick={redo}>
            <Redo2 className="size-5" />
          </Button>
        </div>

        <ConfirmDialog
          open={asking}
          onOpenChange={setAsking}
          title="Discard markup?"
          description="What you drew on this image will be lost."
          cancel="Keep editing"
          action="Discard"
          testIds={{ dialog: 'markup-discard', action: 'markup-discard-confirm' }}
          onConfirm={() => { settled.current = true; leave(); }}
        />
      </DialogContent>
    </Dialog>
  );
}
