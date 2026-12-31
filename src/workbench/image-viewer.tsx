'use client';

import { useContext, useRef, useState, type ReactNode, type Ref } from 'react';

import { GripVertical, ImagePlus, Minus, Plus, RotateCcw, X, type LucideIcon } from 'lucide-react';
import { flushSync } from 'react-dom';

import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { Panel } from '@/components/ui/panel';
import { Spinner } from '@/components/ui/spinner';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { cn } from '@/lib/utils';
import { attachmentSrc } from '@/workbench/attachment-store';
import { useComparisonMotion } from '@/workbench/comparison-motion';
import { AddImageContext, ImageMenuArea, useAddToMessage } from '@/workbench/image-menu';
import { pressDivider, useImageMotion } from '@/workbench/image-motion';
import type { ImageComparison, ImagePayload, LookableImage } from '@/workbench/protocol';
import { NO_TRANSFORM, clampScale, useZoomPan, type ImageTransform } from '@/workbench/zoom-pan';

export type { ImageTransform };

const RESET = NO_TRANSFORM;
/**
 * 1 is this viewer's FITTED size, not merely its hundred percent.
 *
 * The image below is drawn `object-contain` in the box, so at scale 1 the
 * whole of it is already in the room and there is nothing further out to go and
 * see — zooming below 1 would only shrink a fitted image inside a box it
 * already fits. That is why this floor is a constant while the Files tab's is
 * derived (`zoomFloor` in file-preview.tsx): the two agree that the floor is
 * "the whole image fits", and differ only in who does the fitting. Here CSS
 * does it; there the user is looking at real pixels, so the number has to be
 * worked out from the image and the stage (bw-e3dw.17).
 */
const MIN_SCALE = 1;
const MAX_SCALE = 5;

export function changedScale(transform: ImageTransform, by: number): ImageTransform {
  const scale = clampScale(transform.scale + by, MIN_SCALE, MAX_SCALE);
  return scale === MIN_SCALE ? RESET : { ...transform, scale };
}

export function TransformLayer({ transform, children, testId }: { transform: ImageTransform; children: ReactNode; testId?: string }) {
  return (
    <div
      data-testid={testId}
      data-scale={transform.scale}
      data-pan-x={transform.x}
      data-pan-y={transform.y}
      className="absolute inset-0"
      style={{ transform: `translate3d(${transform.x}px, ${transform.y}px, 0) scale(${transform.scale})` }}
    >
      {children}
    </div>
  );
}

/**
 * The box an image is looked at through: the wheel zooms it about the pointer,
 * the hand moves it, and a double click toggles between fitted and doubled.
 *
 * All of that is `useZoomPan`, which the Files tab's preview uses too, so a
 * reader who learns the gesture on one image already knows it on the other.
 */
function ZoomViewport({ transform, onChange, children, testId }: {
  transform: ImageTransform;
  onChange: (transform: ImageTransform) => void;
  children: ReactNode;
  testId: string;
}) {
  const { viewportRef, handlers, cursor, pannable, dragging, zoomTo } = useZoomPan({
    transform,
    onChange,
    minScale: MIN_SCALE,
    maxScale: MAX_SCALE,
  });
  return (
    <div
      ref={viewportRef}
      data-testid={testId}
      data-zoom-viewport=""
      data-pannable={pannable || undefined}
      data-dragging={dragging || undefined}
      className="relative min-h-0 min-w-0 w-full flex-1 overflow-hidden rounded bg-black/30 touch-none"
      style={{ cursor }}
      onDoubleClick={(event) => {
        if (transform.scale > MIN_SCALE) return onChange(RESET);
        const box = event.currentTarget.getBoundingClientRect();
        zoomTo(2, { x: event.clientX - (box.left + box.width / 2), y: event.clientY - (box.top + box.height / 2) });
      }}
      {...handlers}
    >
      {children}
    </div>
  );
}

function Controls({ transform, onChange }: { transform: ImageTransform; onChange: (transform: ImageTransform) => void }) {
  return (
    <Panel tone="media" inset="bar" className="absolute left-1/2 top-4 z-20 flex -translate-x-1/2 gap-1" data-testid="image-zoom-controls">
      <Button variant="media" mode="icon" size="sm" aria-label="Zoom out" disabled={transform.scale === MIN_SCALE} onClick={() => onChange(changedScale(transform, -0.5))}><Minus /></Button>
      <span className="flex min-w-14 items-center justify-center text-xs text-white" data-testid="image-zoom-level">{Math.round(transform.scale * 100)}%</span>
      <Button variant="media" mode="icon" size="sm" aria-label="Zoom in" disabled={transform.scale === MAX_SCALE} onClick={() => onChange(changedScale(transform, 0.5))}><Plus /></Button>
      <Button variant="media" mode="icon" size="sm" aria-label="Reset zoom and position" disabled={transform.scale === MIN_SCALE && transform.x === 0 && transform.y === 0} onClick={() => onChange(RESET)}><RotateCcw /></Button>
    </Panel>
  );
}

/**
 * The image takes the pointer, so a right click lands on the image itself and
 * brings up its menu: the one of `image-menu.tsx`, or the browser's where there
 * is no message to add the image to. It used to be `pointer-events-none`, which
 * sent the click to the viewport behind it and left only the page's own menu
 * (bw-1fhx). Panning is unaffected: the press bubbles to the viewport, and
 * `draggable={false}` stops the browser's own image drag.
 */
function ViewerImage({ image, testId, imageRef }: { imageRef?: Ref<HTMLImageElement>; image: ImagePayload; testId?: string }) {
  // eslint-disable-next-line @next/next/no-img-element
  return <img ref={imageRef} data-testid={testId} src={attachmentSrc(image)} alt={image.alt} className="h-full w-full select-none object-contain" draggable={false} />;
}

function Single({ image, transform, onChange, imageRef }: { imageRef: Ref<HTMLImageElement>; image: ImagePayload; transform: ImageTransform; onChange: (value: ImageTransform) => void }) {
  return (
    <ZoomViewport transform={transform} onChange={onChange} testId="image-zoom-viewport">
      <TransformLayer transform={transform} testId="image-transform"><ViewerImage imageRef={imageRef} image={image} testId="image-viewer-image" /></TransformLayer>
    </ZoomViewport>
  );
}

function SideBySide({ comparison, transform, onChange, transition }: { transition: ReturnType<typeof useComparisonMotion>; comparison: ImageComparison; transform: ImageTransform; onChange: (value: ImageTransform) => void }) {
  return (
    <div ref={transition.enter} data-testid="image-viewer-comparison" data-mode="side_by_side" className="grid min-h-0 w-full flex-1 grid-cols-1 grid-rows-2 gap-3 sm:grid-cols-2 sm:grid-rows-1">
      {[comparison.before, comparison.after].map((side, index) => (
        <figure key={`${index}:${attachmentSrc(side)}`} className="flex min-h-0 min-w-0 flex-col gap-2">
          <ZoomViewport transform={transform} onChange={onChange} testId={`comparison-zoom-viewport-${index}`}>
            <TransformLayer transform={transform} testId={`comparison-transform-${index}`}><ViewerImage image={side} /></TransformLayer>
          </ZoomViewport>
          <figcaption className="text-center text-sm text-white">{side.alt}</figcaption>
        </figure>
      ))}
    </div>
  );
}

/**
 * The line between the two images, and the thing you take hold of to move it.
 *
 * It used to be neither: the line was `pointer-events-none` and the split was
 * moved by a bare range input sitting in the caption row below, which drew as
 * an unlabelled grey circle between the two labels. The manager could not move
 * the line and could not tell what the circle was (bw-kcri). The line is the
 * control now, which is where the hand goes anyway.
 *
 * Its two tones are the theme's surface and ink, so the line can be found over
 * a pale image and a dark one alike (bw-kcri.2).
 *
 * The visible line is two pixels wide, so the strip that takes the pointer is
 * widened around it and the knob marks where to grab. `stopPropagation` on the
 * way down is what settles it against the viewport behind, which pans the
 * image on the same gesture once it is zoomed in.
 */
function Split({ pct, onChange }: { pct: number; onChange: (value: number) => void }) {
  const strip = useRef<HTMLDivElement>(null);
  const handle = useRef<HTMLSpanElement>(null);
  const dragging = useRef(false);
  const place = (clientX: number) => {
    const box = strip.current?.parentElement?.getBoundingClientRect();
    if (box && box.width > 0) onChange(Math.max(0, Math.min(100, ((clientX - box.left) / box.width) * 100)));
  };
  return (
    <div
      ref={strip}
      data-testid="comparison-split"
      role="slider"
      aria-label="Before and after split"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(pct)}
      tabIndex={0}
      className="absolute inset-y-0 z-10 flex w-4 -translate-x-1/2 cursor-ew-resize touch-none justify-center"
      style={{ left: `${pct}%` }}
      onPointerDown={(event) => {
        event.stopPropagation();
        dragging.current = true;
        strip.current?.setPointerCapture?.(event.pointerId);
        pressDivider(handle.current, 'knob');
        place(event.clientX);
      }}
      onPointerMove={(event) => { if (dragging.current) place(event.clientX); }}
      onPointerUp={() => { dragging.current = false; }}
      onPointerCancel={() => { dragging.current = false; }}
      onKeyDown={(event) => {
        if (event.key === 'ArrowLeft') { event.preventDefault(); onChange(Math.max(0, pct - 2)); }
        if (event.key === 'ArrowRight') { event.preventDefault(); onChange(Math.min(100, pct + 2)); }
      }}
    >
      <span aria-hidden data-testid="comparison-divider" className="h-full w-0.5 bg-background ring-1 ring-foreground" />
      <span ref={handle} aria-hidden className="absolute top-1/2 flex size-7 -translate-y-1/2 items-center justify-center rounded-full bg-background text-foreground ring-1 ring-foreground shadow">
        <GripVertical className="size-4" />
      </span>
    </div>
  );
}

function Wipe({ comparison, transform, onChange, transition }: { transition: ReturnType<typeof useComparisonMotion>; comparison: ImageComparison; transform: ImageTransform; onChange: (value: ImageTransform) => void }) {
  const { split: pct, setSplit: setPct } = transition;
  return (
    <div ref={transition.enter} className="flex min-h-0 w-full flex-1 flex-col gap-3" data-testid="image-viewer-comparison" data-mode="wipe">
      <ZoomViewport transform={transform} onChange={onChange} testId="comparison-zoom-viewport">
        <TransformLayer transform={transform} testId="comparison-transform-after"><ViewerImage image={comparison.after} /></TransformLayer>
        {/* The clip also clips hit testing, so a right click left of the line
            reaches the before image and one right of it the after image. */}
        <div className="absolute inset-0 overflow-hidden" style={{ clipPath: `inset(0 ${100 - pct}% 0 0)` }}>
          <TransformLayer transform={transform} testId="comparison-transform-before"><ViewerImage image={comparison.before} /></TransformLayer>
        </div>
        <Split pct={pct} onChange={setPct} />
      </ZoomViewport>
      {/* The same two columns the inline widget captions itself with, so the
          image the user clicked and the one that opened read alike. Full
          width: squeezed into a centred `max-w-xl` beside the old slider, two
          sentence-long labels broke into a stack of short ragged lines. */}
      <div className="flex w-full items-start gap-6 px-2 text-xs text-white">
        <p data-testid="comparison-before-label" className="min-w-0 flex-1">
          <span className="font-medium">Before</span> {comparison.before.alt}
        </p>
        <p data-testid="comparison-after-label" className="min-w-0 flex-1 text-right">
          <span className="font-medium">After</span> {comparison.after.alt}
        </p>
      </div>
    </div>
  );
}

/** Something to do with the image in the viewer: a round button over its name. */
export function ViewerAction({ icon: Icon, label, busy = false, onClick, testId }: {
  icon: LucideIcon;
  label: string;
  busy?: boolean;
  onClick: () => void;
  testId?: string;
}) {
  return (
    <Button variant="media" size="none" data-testid={testId} disabled={busy} onClick={onClick}
      className="group min-w-16 flex-col gap-1.5 text-xs font-normal hover:bg-transparent">
      <span className="flex size-12 items-center justify-center rounded-full bg-white/15 transition-colors group-hover:bg-white/25">
        {busy ? <Spinner /> : <Icon className="size-5" aria-hidden />}
      </span>
      {label}
    </Button>
  );
}

function AddToMessage({ image, onAdded }: { image: ImagePayload; onAdded: () => void }) {
  const { add, adding } = useAddToMessage(onAdded);
  return (
    <ViewerAction icon={ImagePlus} label="Add to message" busy={adding} testId="image-viewer-add"
      onClick={() => add?.({ src: attachmentSrc(image), alt: image.alt })} />
  );
}

/**
 * `children` is drawn inside the dialog, over the image — which is where the
 * steps to the next and the previous image go (`attachment-viewer.tsx`).
 * Drawn outside, they would sit behind the dialog's overlay and take no click.
 *
 * `actions` is the row of `ViewerAction`s below a single image. Without it an
 * image can be added to the message, where there is one.
 */
export function ImageViewer({ image, onClose: dismiss, children, actions, onOpen }: {
  image: LookableImage;
  onOpen?: (node: HTMLImageElement | null) => Animation | undefined;
  onClose: () => void;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  const [transform, setTransform] = useState<ImageTransform>(RESET);
  const viewer = useRef<HTMLDivElement>(null);
  // A step to another image starts it fitted: the zoom was taken for the
  // last one and means nothing on this.
  const [shown, setShown] = useState(image);
  if (shown !== image) {
    setShown(image);
    setTransform(RESET);
  }
  const comparison: ImageComparison | null = 'mode' in image ? image : null;
  const [comparisonMode, setComparisonMode] = useState<ImageComparison['mode'] | null>(comparison?.mode ?? null);
  const single: ImagePayload | null = 'mode' in image ? null : image;
  const label = comparison ? `${comparison.before.alt} and ${comparison.after.alt}` : single?.alt;
  const motion = useImageMotion(viewer, image, onOpen);
  const transition = useComparisonMotion(comparison);
  const onClose = () => {
    transition.close();
    dismiss();
  };
  const interruptZoom = () => {
    // The comparison entrance runs on a separate element. Let it finish
    // while gestures take over the zoom layer inside it.
    const displayed = motion.interrupt();
    // Update the pointer handlers and the native wheel listener before
    // this same event reaches the viewport. Direct input skips this render.
    if (displayed) flushSync(() => setTransform(displayed));
  };
  const addable = useContext(AddImageContext) !== null;
  const row = single && (actions ?? (addable && <AddToMessage image={single} onAdded={onClose} />));
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent ref={viewer} shape="screen" still hideClose overlayClassName={row ? 'bg-black sm:bg-black/80' : 'bg-black/80'} aria-describedby={undefined} aria-label={label || 'Image'} data-testid="image-viewer" className={cn('flex h-full w-full flex-col items-center justify-center p-2 pt-16 sm:p-6 sm:pt-16', row ? 'pb-28 sm:pb-28' : 'pb-16 sm:pb-16')}
        onWheelCapture={interruptZoom}
        onPointerDownCapture={e => { if (!(e.target as Element).closest('button')) interruptZoom(); }}>
        <DialogTitle className="sr-only">{label || 'Image'}</DialogTitle>
        <Controls transform={transform} onChange={next => { motion.zoom(next); setTransform(next); }} />
        {comparison && <Panel asChild tone="media" inset="bar">
          <ToggleGroup type="single" variant="media" size="sm" className="absolute bottom-3 left-1/2 z-20 -translate-x-1/2 gap-1" aria-label="Comparison layout" value={comparisonMode ?? ''} onValueChange={mode => { if (mode === 'wipe' || mode === 'side_by_side') {
              transition.switchLayout();
              setComparisonMode(mode);
            } }}>
            <ToggleGroupItem value="side_by_side">Side by side</ToggleGroupItem>
            <ToggleGroupItem value="wipe">Wipe</ToggleGroupItem>
          </ToggleGroup>
        </Panel>}
        <ImageMenuArea onAdd={onClose}>
          {comparison && comparisonMode === 'side_by_side' && <SideBySide transition={transition} comparison={comparison} transform={transform} onChange={setTransform} />}
          {comparison && comparisonMode === 'wipe' && <Wipe transition={transition} comparison={comparison} transform={transform} onChange={setTransform} />}
          {single && <Single imageRef={motion.open} image={single} transform={transform} onChange={setTransform} />}
        </ImageMenuArea>
        {row && <div data-testid="image-viewer-actions" className="absolute inset-x-0 bottom-4 z-20 flex justify-center gap-4">{row}</div>}
        {children}
        <Button variant="media" mode="icon" size="sm" aria-label="Close the image" data-testid="image-viewer-close" className="absolute right-4 top-4 z-20" onClick={onClose}><X /></Button>
      </DialogContent>
    </Dialog>
  );
}
