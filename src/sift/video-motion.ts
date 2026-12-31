/** A card and its player share one still frame across the route change. */
import { useLayoutEffect, useRef, type MouseEvent, type RefObject } from 'react';

import { animateAction, cancelOverlay, motionAllowed, playExit } from '@/lib/interaction-motion';
import { captureMedia, mediaTransform, positionFrame, visibleBox } from '@/lib/media-motion';
import { LISTS } from '@/sift/paths';

interface Origin {
  address: string;
  id: string;
  shelf?: string;
  left: Map<string, number>;
  top: number;
  pointer: boolean;
}

interface Frame {
  canvas: HTMLCanvasElement;
  box: DOMRect;
}

// The lists unmount on desktop. Never keep a reference to their DOM or data.
let origin: Origin | undefined;
let pending: { id: string; frame: Frame; timer: number } | undefined;
let returning: { origin: Origin; frame?: Frame } | undefined;
const panes = (library: HTMLElement) => Array.from(library.querySelectorAll<HTMLElement>('[data-shelf] .sift-scroll'));
const shelfOf = (node: HTMLElement) => node.closest<HTMLElement>('[data-shelf]')?.dataset.shelf;

function clearPending() {
  if (!pending) return;
  window.clearTimeout(pending.timer);
  pending.frame.canvas.remove();
  pending = undefined;
}

// Back can arrive while the player bundle is still loading. The router may
// also commit the new cards inside its own popstate listener.
function returnWhileLoading() {
  clearPending();
  if (!origin || location.href !== origin.address) return;
  returning = { origin };
  origin = undefined;
}

export function openVideo(event: MouseEvent<HTMLAnchorElement>) {
  if (event.button || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
  const link = event.currentTarget;
  const card = link.closest<HTMLElement>('[data-video-id]');
  const id = card?.dataset.videoId;
  if (!card || !id) return;
  clearPending();
  returning = undefined;
  const pointer = event.detail > 0;
  if (location.pathname === LISTS) {
    const library = link.closest<HTMLElement>('[data-shelves]');
    const left = new Map<string, number>();
    if (library) for (const pane of panes(library)) left.set(shelfOf(pane)!, pane.scrollLeft);
    origin = { id, address: location.href, shelf: shelfOf(link), top: library?.scrollTop ?? 0, left, pointer };
    window.addEventListener('popstate', returnWhileLoading, { capture: true, once: true });
  }
  const tile = card.querySelector<HTMLElement>('[data-thumbnail]');
  if (!tile) return;
  cancelOverlay(tile);
  const box = pointer && visibleBox(tile);
  if (!box) return;
  const canvas = captureMedia(tile.querySelector('img'), box);
  if (!canvas) return;
  canvas.style.objectFit = 'cover';
  positionFrame(canvas, box);
  // A cancelled route or a failed lazy import must not leave a floating frame.
  pending = { id, frame: { canvas, box }, timer: window.setTimeout(clearPending, 1500) };
}

export function restoreShelves(library: HTMLDivElement | null) {
  if (!library) return;
  if (!returning && window.event?.type === 'popstate') returnWhileLoading();
  if (!returning?.origin.shelf || returning.origin.address !== location.href) return;
  const { left, top } = returning.origin;
  for (const pane of panes(library)) pane.scrollLeft = left.get(shelfOf(pane)!) ?? 0;
  library.scrollTop = top;
  // The original card may have been removed while the video was open.
  returning = undefined;
}

// Link refs run before the shelf's ref. Restore scroll before measuring the target.
export function restoreCard(link: HTMLAnchorElement | null) {
  if (!link) return;
  if (!returning && window.event?.type === 'popstate') returnWhileLoading();
  if (!returning) return;
  const { origin: place, frame } = returning;
  const card = link.closest<HTMLElement>('[data-video-id]');
  if (card?.dataset.videoId !== place.id || shelfOf(link) !== place.shelf || place.address !== location.href) return;
  restoreShelves(link.closest('[data-shelves]'));
  returning = undefined;
  link.focus({ preventScroll: true });
  if (!frame) return;
  const tile = card.querySelector<HTMLElement>('[data-thumbnail]');
  if (!tile) return;
  const shrink = () => {
    const target = visibleBox(tile);
    if (!target || pending || place.address !== location.href) return;
    frame.canvas.style.opacity = '0';
    playExit(tile, frame.canvas, frame.box, 'return-video', [
      { translate: '0 0', scale: '1', opacity: 1 },
      { ...mediaTransform(frame.box, target), opacity: .35 },
    ], 170);
  };
  // Virtual grids restore their scroll in the parent layout effect, after
  // card refs attach. Wait for that commit, still before the next paint.
  if (place.shelf) shrink();
  else queueMicrotask(shrink);
}

function currentFrame(media: HTMLElement, moving?: HTMLCanvasElement): Frame | undefined {
  const box = visibleBox(moving ?? media);
  if (!box) return;
  const canvas = moving ?? captureMedia(media.querySelector('video'), box) ?? captureMedia(media.querySelector('img'), box);
  if (canvas) return { canvas, box };
}

/** Keep playback independent of decoding and the transition. */
export function useVideoTransition(
  scroller: RefObject<HTMLDivElement>, id: string, phone: boolean, away: boolean, broken: boolean,
  loaded: boolean, drawn: boolean,
) {
  const finish = useRef<() => void>();
  const arrived = useRef(false);
  useLayoutEffect(() => {
    const root = scroller.current;
    const media = root?.querySelector<HTMLElement>('[data-player-media]');
    window.removeEventListener('popstate', returnWhileLoading, true);
    if (!root || !media || away) return;
    let canvas: HTMLCanvasElement | undefined;
    let animation: Animation | undefined;
    let landed = false;
    let ready = false;
    const clear = () => {
      animation?.cancel();
      animation = undefined;
      if (canvas) {
        canvas.remove();
        media.style.removeProperty('opacity');
        canvas = undefined;
      }
    };
    const blend = () => {
      ready = true;
      if (!canvas || !landed) return;
      landed = false;
      canvas.style.opacity = '0';
      animation = animateAction(canvas, 'video-ready', [{ opacity: 1 }, { opacity: 0 }], 100);
      if (animation) animation.addEventListener('finish', clear, { once: true });
      else clear();
    };
    finish.current = blend;
    const poster = (event: Event) => {
      if (event.target instanceof HTMLImageElement && event.target.naturalWidth) blend();
    };
    const back = () => {
      if (phone || !origin || location.href !== origin.address) return;
      const frame = origin.pointer && origin.id === id ? currentFrame(media, canvas) : undefined;
      returning = { origin, frame };
      origin = undefined;
      clear();
    };
    window.addEventListener('popstate', back, true);
    media.addEventListener('load', poster, true);
    arrived.current = false;
    if (pending?.id === id) {
      const { frame } = pending;
      clearPending();
      root.scrollTop = 0;
      const box = visibleBox(media);
      if (box) {
        arrived.current = true;
        canvas = frame.canvas;
        positionFrame(canvas, box);
        media.style.opacity = '0';
        animation = animateAction(canvas, 'open-video', [
          mediaTransform(box, frame.box), { translate: '0 0', scale: '1' },
        ], 220);
        if (animation) animation.addEventListener('finish', () => {
          if (!canvas) return;
          // Let the poster follow the player through resizes and scrolling.
          Object.assign(canvas.style, { position: 'absolute', inset: '0', width: '100%', height: '100%', zIndex: 'auto' });
          media.appendChild(canvas);
          media.style.removeProperty('opacity');
          landed = true;
          if (ready || media.querySelector('img')?.naturalWidth) blend();
        }, { once: true });
        else clear();
      }
    }
    return () => {
      // The router may unmount the page synchronously inside its own
      // popstate listener, before the listener above gets its turn.
      if (window.event?.type === 'popstate' && !returning) back();
      clear();
      finish.current = undefined;
      media.removeEventListener('load', poster, true);
      window.removeEventListener('popstate', back, true);
    };
  }, [id, scroller, phone, away]);

  useLayoutEffect(() => {
    if (broken || (loaded && drawn)) finish.current?.();
    if (!loaded || !arrived.current) return;
    arrived.current = false;
    if (motionAllowed()) animateAction(scroller.current?.querySelector('[data-video-details]'), 'video-details', [
      { opacity: .35 }, { opacity: 1 },
    ], 160);
  }, [id, loaded, drawn, broken, scroller]);
}

/** Measure the rendered position only on direct layout changes. An interrupted
 * move starts from the interpolated position, before cancelling the old effect. */
export function usePlayerLayout(stage: HTMLDivElement | null, theater: boolean, panel: string | null, full: boolean) {
  const before = useRef<{ from: DOMRect; duration: number }>();
  const running = useRef<(Animation | undefined)[]>([]);
  const cancel = () => {
    for (const animation of running.current) animation?.cancel();
    running.current = [];
  };

  useLayoutEffect(() => {
    const change = before.current;
    before.current = undefined;
    cancel();
    const player = stage?.firstElementChild;
    if (full || !change || !player) return;
    const { from, duration } = change;
    const box = visibleBox(player);
    if (!box || (box.width === from.width && box.height === from.height)) return;
    // Theater may add black bars. The picture stays proportional to its height.
    const start = { ...mediaTransform(box, from), scale: String(from.height / box.height) };
    const details = stage.nextElementSibling;
    running.current = [
      animateAction(player, 'player-layout', [start, { translate: '0 0', scale: '1' }], duration),
      animateAction(details, 'player-details', [
        { translate: `0 ${from.bottom - box.bottom}px` }, { translate: '0 0' },
      ], duration),
    ];
  }, [stage, theater, panel, full]);

  return (event: MouseEvent<HTMLElement>) => {
    const trigger = (event.target as Element).closest<HTMLElement>('[data-player-layout]');
    if (!trigger || !stage || full || !event.detail) return;
    const from = visibleBox(stage.firstElementChild);
    if (from) before.current = { from, duration: trigger.dataset.playerLayout === 'theater' ? 240 : 220 };
  };
}
