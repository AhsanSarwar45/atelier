import { useCallback, useContext, useLayoutEffect, useRef, useState } from 'react';

import { animateAction, cancelOverlay, motionAllowed, playExit } from '@/lib/interaction-motion';
import { captureMedia, mediaTransform, visibleBox } from '@/lib/media-motion';
import { ChatMotion } from '@/workbench/chat-motion';
import type { ImageComparison } from '@/workbench/protocol';

export interface ComparisonSource {
  comparison: ImageComparison;
  frame: HTMLElement;
  split: number;
  setSplit: (value: number) => void;
}

// Measure the image inside its letterbox. The two layouts have opposite DOM
// orders because a wipe paints the original over the updated image.
function imageBounds(root: HTMLElement | null, originals?: (HTMLImageElement | undefined)[]) {
  if (!root?.isConnected || !motionAllowed()) return [];
  const images = Array.from(root.querySelectorAll('img'));
  if (root.dataset.mode === 'wipe') images.reverse();
  return images.map((image, index) => {
    const rect = visibleBox(image);
    // A new img can still report zero dimensions at ref attachment, even
    // for a cached URL. Both layouts display the same pair in the same order.
    const decoded = image.naturalWidth ? image : originals?.[index];
    if (!rect || !decoded?.naturalWidth || !decoded.naturalHeight) return;
    const ratio = Math.min(rect.width / decoded.naturalWidth, rect.height / decoded.naturalHeight);
    const width = decoded.naturalWidth * ratio;
    const height = decoded.naturalHeight * ratio;
    const box = new DOMRect(rect.left + (rect.width - width) / 2, rect.top + (rect.height - height) / 2, width, height);
    const viewport = image.closest<HTMLElement>('[data-zoom-viewport]');
    const bounds = viewport?.getBoundingClientRect() ?? (root.dataset.mode === 'wipe' ? root.getBoundingClientRect() : box);
    return { image, box, viewport, bounds };
  });
}

// The divider is relative to the viewport. The returning canvas contains
// the whole image, which can extend beyond any edge after zooming or panning.
function crop({ box, bounds }: { box: DOMRect; bounds: DOMRect }, split: number) {
  const right = bounds.left + bounds.width * split / 100;
  const percent = (distance: number, size: number) => Math.min(100, Math.max(0, 100 * distance / size)) + '%';
  return `inset(${percent(bounds.top - box.top, box.height)} ${percent(box.right - right, box.width)} ${percent(box.bottom - bounds.bottom, box.height)} ${percent(bounds.left - box.left, box.width)})`;
}

// Changing layouts replaces both img elements. Keep the previously decoded
// pixels in their new zoom layers until the browser can paint each image.
function keepFrame(image: HTMLImageElement, from: { image: HTMLImageElement; box: DOMRect }) {
  if (image.complete && image.naturalWidth) return;
  const preview = captureMedia(from.image, from.box);
  if (!preview) return;
  Object.assign(preview.style, { position: 'absolute', inset: '0', width: '100%', height: '100%' });
  image.after(preview);
  const remove = () => preview.remove();
  if (image.decode) void image.decode().then(remove, remove);
  else {
    image.addEventListener('load', remove, { once: true });
    image.addEventListener('error', remove, { once: true });
  }
  return preview;
}

export function useComparisonMotion(comparison: ImageComparison | null) {
  const chat = useContext(ChatMotion);
  const [source] = useState(() => chat?.comparison.current?.comparison === comparison ? chat.comparison.current : null);
  const [split, setSplit] = useState(source?.split ?? 50);
  const frame = useRef<HTMLElement | null>(null);
  const previous = useRef<{ images: ReturnType<typeof imageBounds>; split: number }>();
  const active = useRef<Animation[]>([]);
  const cancel = useCallback(() => {
    for (const animation of active.current) animation.cancel();
    active.current = [];
  }, []);
  useLayoutEffect(() => {
    if (source && chat) chat.comparison.current = null;
    return cancel;
  }, [cancel, chat, source]);

  function switchLayout() {
    previous.current = { images: imageBounds(frame.current), split };
    cancel();
  }

  // The dialog portal can mount after its parent. Start when both sides have
  // their final size. A wipe opens as one viewport, including its divider.
  const enter = useCallback((root: HTMLDivElement | null) => {
    frame.current = root;
    if (!root) return;
    const switching = previous.current;
    const from = switching?.images ?? imageBounds(source?.frame ?? null);
    previous.current = undefined;
    if (!from.length) return;
    const target = imageBounds(root, from.map(item => item?.image));
    const wipe = root.dataset.mode === 'wipe';
    for (const [i, next] of target.entries()) {
      const start = from[i];
      if (!start || !next) continue;
      if (!switching) cancelOverlay(start.image);
      const preview = keepFrame(next.image, start);
      if (!switching && wipe && i === 1) continue;
      const frames: [Keyframe, Keyframe] = [
        { ...mediaTransform(next.box, start.box, true), opacity: .85 },
        { translate: '0 0', scale: '1', opacity: 1 },
      ];
      // Both sides start at the same position. Keep the right side clipped
      // at the old divider until the images have moved apart.
      if (switching && !wipe && i === 1 && next.bounds.width) {
        const divider = start.bounds.left + start.bounds.width * switching.split / 100;
        const fraction = (divider - start.box.left) / start.box.width;
        const left = next.box.left - next.bounds.left + next.box.width * fraction;
        frames[0].clipPath = `inset(0 0 0 ${Math.max(0, Math.min(100, left * 100 / next.bounds.width))}%)`;
        frames[1].clipPath = 'inset(0 0 0 0%)';
      }
      const nodes = switching && wipe ? [next.image, preview] : [next.viewport];
      for (const node of nodes) {
        const animation = animateAction(node, switching ? 'comparison-layout' : 'comparison-open', frames, 220);
        if (animation) active.current.push(animation);
      }
    }
  }, [source]);

  function close() {
    if (!source?.frame.isConnected) return;
    source.setSplit(split);
    const targets = imageBounds(source.frame);
    const wipe = frame.current?.dataset.mode === 'wipe';
    const current = imageBounds(frame.current);
    // Paint the updated image first, then the clipped original.
    for (const i of [1, 0]) {
      const start = current[i];
      const end = targets[i];
      if (!start || !end) continue;
      const canvas = captureMedia(start.image, start.box);
      if (!canvas) continue;
      playExit(end.image, canvas, start.box, 'comparison-close', [
        { scale: '1', translate: '0 0', clipPath: crop(start, wipe && i === 0 ? split : 100), opacity: 1 },
        { ...mediaTransform(start.box, end.box, true), clipPath: crop(end, source.comparison.mode === 'wipe' && i === 0 ? split : 100), opacity: .75 },
      ], 170);
    }
    cancel();
  }

  return { enter, switchLayout, split, setSplit, close };
}
