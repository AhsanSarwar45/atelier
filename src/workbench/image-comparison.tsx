'use client';

import { useCallback, useContext, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';

import { ZoomIn } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { attachmentSrc } from '@/workbench/attachment-store';
import { ChatMotion } from '@/workbench/chat-motion';
import { pressDivider } from '@/workbench/image-motion';
import { inlineMediaBounds } from '@/workbench/media-bounds';
import type { ImageComparison } from '@/workbench/protocol';

/**
 * The line between the two images, drawn so it can be found on either.
 *
 * A single-coloured line is only ever visible on half the images it could be
 * drawn over: the theme's own line vanished into the dark chip strip the
 * manager was comparing, and a white one vanishes just as completely into a
 * screenshot of a white page (bw-kcri). Two tones, taken from the same pair the
 * theme already uses for a surface and the ink on it, means one of them always
 * contrasts — the core carries it on a pale image and the outline on a dark
 * one, in either theme.
 */
const DIVIDER = 'w-0.5 bg-background ring-1 ring-foreground';

/**
 * Why the wheel does nothing here, while it zooms every other image surface
 * (bw-gy6z).
 *
 * This is the thumbnail sitting inside a message, not the viewer. Two things
 * are already spoken for on it: the drag is the wipe's split, which is the only
 * way to move the line, and the wheel is the transcript's scroll. An image
 * that ate the wheel would be an image the user could not scroll past — the
 * transcript would snag every time the pointer crossed one, which is worse than
 * anything zooming here would buy. So the gesture lives one level up, in
 * `image-viewer.tsx`, which this opens through `onLook` — the same route the
 * image grid takes, so there is one zoomable surface rather than three.
 */

export function ImageComparisonView({ comparison, onLook }: {
  comparison: ImageComparison;
  onLook?: (comparison: ImageComparison) => void;
}) {
  const [pct, setPct] = useState(50);
  const frame = useRef<HTMLDivElement>(null);
  const motion = useContext(ChatMotion);
  function open() {
    if (motion && frame.current) motion.comparison.current = { comparison, frame: frame.current, split: pct, setSplit: setPct };
    onLook?.(comparison);
  }
  const divider = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);
  const place = useCallback((event: ReactPointerEvent<HTMLDivElement>) => {
    const box = frame.current?.getBoundingClientRect();
    if (box) setPct(Math.max(0, Math.min(100, ((event.clientX - box.left) / box.width) * 100)));
  }, []);

  if (comparison.mode === 'side_by_side') {
    return (
      <div ref={frame} data-testid="image-comparison" data-mode="side_by_side" className="mb-2 grid max-w-2xl grid-cols-2 gap-2">
        {[comparison.before, comparison.after].map((image, index) => (
          <figure key={`${index}:${attachmentSrc(image)}`} className="flex min-w-0 flex-col items-center">
            {onLook ? <Button type="button" variant="foreground" aria-label={`Open ${image.alt} comparison to zoom`}
              className="block h-auto w-full whitespace-normal p-0" onClick={open}>
              {/* eslint-disable-next-line @next/next/no-img-element */}
              <img src={attachmentSrc(image)} alt={image.alt} className="cursor-zoom-in rounded border border-border/60 object-contain transition-opacity hover:opacity-90" style={inlineMediaBounds(image)} />
            </Button> : (
              // eslint-disable-next-line @next/next/no-img-element
              <img src={attachmentSrc(image)} alt={image.alt} className="rounded border border-border/60 object-contain" style={inlineMediaBounds(image)} />
            )}
            <figcaption className="mt-1 text-xs text-muted-foreground">{image.alt}</figcaption>
          </figure>
        ))}
      </div>
    );
  }

  // A wipe's labels and its zoom control sit UNDER the image, not on it.
  // Laid over it they were readable only while the image was big enough to
  // have spare room, and a comparison is often the opposite of that: the proof
  // of a spacing change is a strip of chips a few dozen pixels tall. On the one
  // the manager was looking at, the two labels — each a whole sentence, because
  // a label here is the alt text the agent wrote — were wider than the image
  // and hid all of it, and the round zoom button pinned to the top corner was
  // taller than the image, so the frame's own overflow cut it in half
  // (bw-7v5c). Below it, neither can cover the image and nothing clips them,
  // whatever shape the image turns out to be.
  //
  // Which side is which then has to be said in words. Side by side, position
  // says it; a wipe draws both halves in one box, so the caption names them.
  return (
    <Panel tone="frame" inset="none" className="mb-2 inline-block max-w-2xl overflow-hidden align-top">
    <div
      ref={frame}
      data-testid="image-comparison"
      data-mode="wipe"
      role="slider"
      aria-label="Before and after"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(pct)}
      tabIndex={0}
      className="relative block max-w-full select-none overflow-hidden"
      style={{ touchAction: 'none' }}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        dragging.current = true;
        frame.current?.setPointerCapture?.(event.pointerId);
        pressDivider(divider.current, 'bar');
        place(event);
      }}
      onPointerMove={(event) => { if (dragging.current) place(event); }}
      onPointerUp={() => { dragging.current = false; }}
      onPointerCancel={() => { dragging.current = false; }}
      onPointerLeave={() => { dragging.current = false; }}
      onKeyDown={(event) => {
        if (event.key === 'ArrowLeft') setPct((value) => Math.max(0, value - 2));
        if (event.key === 'ArrowRight') setPct((value) => Math.min(100, value + 2));
      }}
    >
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img
        src={attachmentSrc(comparison.after)}
        alt={comparison.after.alt}
        className="block object-contain"
        style={inlineMediaBounds(comparison.after)}
        draggable={false}
      />
      <div className="absolute inset-y-0 left-0 overflow-hidden" style={{ width: `${pct}%` }}>
        {/* eslint-disable-next-line @next/next/no-img-element */}
        <img src={attachmentSrc(comparison.before)} alt={comparison.before.alt} className="absolute left-0 top-0 h-full w-auto max-w-none" draggable={false} />
      </div>
      <div ref={divider} data-testid="comparison-divider" className={`absolute inset-y-0 cursor-ew-resize ${DIVIDER}`} style={{ left: `${pct}%` }} />
    </div>
    <div className="flex items-start gap-3 border-t border-border/60 px-2 py-1.5">
      <p data-testid="comparison-before-label" className="min-w-0 flex-1 text-xs text-muted-foreground">
        <span className="font-medium text-foreground">Before</span> {comparison.before.alt}
      </p>
      <p data-testid="comparison-after-label" className="min-w-0 flex-1 text-right text-xs text-muted-foreground">
        <span className="font-medium text-foreground">After</span> {comparison.after.alt}
      </p>
      {onLook && <Button
        variant="secondary"
        mode="icon"
        size="sm"
        radius="full"
        aria-label="Open comparison to zoom"
        className="shrink-0"
        onClick={open}
      >
        <ZoomIn />
      </Button>}
    </div>
    </Panel>
  );
}
