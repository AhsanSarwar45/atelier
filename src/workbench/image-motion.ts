import { useCallback, useContext, useLayoutEffect, useRef, type MouseEvent, type RefObject } from 'react';

import { animateAction, cancelOverlay, motionAllowed, playExit, reveal, useMotionChange } from '@/lib/interaction-motion';
import { ChatMotion } from '@/workbench/chat-motion';
import type { ImageComparison, LookableImage } from '@/workbench/protocol';
import type { ImageTransform } from '@/workbench/zoom-pan';

export function pressDivider(handle: HTMLElement | null, kind: 'bar' | 'knob') {
  animateAction(handle, 'comparison-divider', [
    { scale: '1' }, { scale: kind === 'bar' ? '2.2 1' : '1.28' }, { scale: '1' },
  ]);
}

export function useThumbnailSource() {
  const chat = useContext(ChatMotion);
  return (event: MouseEvent<HTMLElement>) => {
    if (chat) chat.thumbnail.current = motionAllowed() ? event.currentTarget.querySelector('img') : null;
  };
}

// Single images use object-contain. Scale uniformly, including wide screenshots.
function thumbnailFrame(source: HTMLImageElement, image: HTMLImageElement, box: DOMRect) {
  if (!source?.isConnected || source.src !== image.src || !motionAllowed()) return;
  const target = source.getBoundingClientRect();
  if (!target.width || !target.height || target.bottom <= 0 || target.top >= innerHeight ||
      target.right <= 0 || target.left >= innerWidth) return;
  if (!box.width || !box.height) return;
  const x = target.left - box.left + (target.width - box.width) / 2;
  const y = target.top - box.top + (target.height - box.height) / 2;
  return {
    translate: `${x}px ${y}px`,
    scale: String(Math.min(target.width / box.width, target.height / box.height)),
    opacity: .5,
  };
}

// A cloned img may paint a blank first frame. Copy the decoded pixels now,
// keeping the backing store bounded by the viewport even at maximum zoom.
function captureImage(image: HTMLImageElement, box: DOMRect) {
  const { naturalWidth, naturalHeight } = image;
  if (!image.complete || !naturalWidth || !naturalHeight) return;
  const scale = Math.min(1, Math.min(box.width, innerWidth) / naturalWidth, Math.min(box.height, innerHeight) / naturalHeight);
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(naturalWidth * scale));
  canvas.height = Math.max(1, Math.round(naturalHeight * scale));
  canvas.style.objectFit = 'contain';
  const context = canvas.getContext('2d');
  if (!context) return;
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  return canvas;
}

export function useImageMotion(
  viewer: RefObject<HTMLElement>, image: LookableImage, mode: ImageComparison['mode'] | null,
) {
  const chat = useContext(ChatMotion);
  const source = useRef<HTMLImageElement | null>(null);
  const active = useRef<Animation[]>([]);
  const cancel = useCallback(() => {
    for (const animation of active.current) animation.cancel();
    active.current = [];
  }, []);
  useLayoutEffect(() => cancel, [image, cancel]);

  // The portal may mount after the viewer. A stable ref runs once when the
  // actual image is available. Never take over the layer used for panning.
  const open = useCallback((node: HTMLImageElement | null) => {
    if (!node || !chat?.thumbnail.current) return;
    source.current = chat.thumbnail.current;
    chat.thumbnail.current = null;
    cancelOverlay(source.current);
    const from = thumbnailFrame(source.current, node, node.getBoundingClientRect());
    if (!from) return;
    const animation = animateAction(node, 'open-image', [from, { translate: '0 0', scale: '1', opacity: 1 }], 220);
    if (animation) active.current.push(animation);
  }, [chat]);

  function close() {
    const node = viewer.current?.querySelector<HTMLImageElement>('[data-scale] img');
    if (!node || !source.current || !motionAllowed()) return;
    const box = node.getBoundingClientRect();
    const to = thumbnailFrame(source.current, node, box);
    if (!to) return;
    const snapshot = captureImage(node, box);
    if (snapshot) playExit(source.current, snapshot, box, 'close-image', [
      { opacity: getComputedStyle(node).opacity, scale: '1', translate: '0 0' }, to,
    ], 170);
  }

  useMotionChange('comparison', mode, previous => {
    if (!mode || !previous || !viewer.current) return;
    cancel();
    const vertical = mode === 'side_by_side' && viewer.current.clientWidth < 640;
    const images = viewer.current.querySelectorAll('[data-scale] img');
    images.forEach((node, index) => {
      const distance = index ? -12 : 12;
      const animation = reveal(node, 'comparison-layout', vertical ? 0 : distance, vertical ? distance : 0, 180);
      if (animation) active.current.push(animation);
    });
  });

  // Both comparison layers share a transform. Sample it before cancelling
  // the animation so a gesture starts at the displayed scale and position.
  function interrupt(): ImageTransform | undefined {
    if (!active.current.some(animation => animation.playState !== 'finished')) return;
    const layer = viewer.current?.querySelector('[data-scale]');
    const matrix = layer && /^matrix(3d)?\((.+)\)$/.exec(getComputedStyle(layer).transform);
    cancel();
    if (!matrix) return;
    // The layer only uses translation and uniform scale.
    const values = matrix[2].split(',').map(Number);
    const offset = matrix[1] ? 12 : 4;
    return { scale: values[0], x: values[offset], y: values[offset + 1] };
  }

  // Read both transforms before writing either one.
  function zoom(next: ImageTransform) {
    if (!motionAllowed()) return cancel();
    const layers = viewer.current?.querySelectorAll<HTMLElement>('[data-scale]') ?? [];
    const starts = Array.from(layers, layer => ({ layer, from: getComputedStyle(layer).transform }));
    cancel();
    for (const { layer, from } of starts) {
      const animation = animateAction(layer, next.scale === 1 ? 'reset-zoom' : 'zoom', [
        { transform: from },
        { transform: `translate3d(${next.x}px,${next.y}px,0) scale(${next.scale})` },
      ], 300);
      if (animation) active.current.push(animation);
    }
  }
  return { open, close, interrupt, zoom };
}
