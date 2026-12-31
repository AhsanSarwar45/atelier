import { useCallback, useLayoutEffect, useRef, type RefObject } from 'react';

import { animateAction, motionAllowed, reveal, useMotionChange } from '@/lib/interaction-motion';
import type { ImageComparison, LookableImage } from '@/workbench/protocol';
import type { ImageTransform } from '@/workbench/zoom-pan';

export function pressDivider(handle: HTMLElement | null, kind: 'bar' | 'knob') {
  animateAction(handle, 'comparison-divider', [
    { scale: '1' }, { scale: kind === 'bar' ? '2.2 1' : '1.28' }, { scale: '1' },
  ]);
}

export function useImageMotion(
  viewer: RefObject<HTMLElement>, image: LookableImage, mode: ImageComparison['mode'] | null,
  onOpen?: (node: HTMLImageElement | null) => Animation | undefined,
) {
  const active = useRef<Animation[]>([]);
  const cancel = useCallback(() => {
    for (const animation of active.current) animation.cancel();
    active.current = [];
  }, []);
  useLayoutEffect(() => cancel, [image, cancel]);

  const open = useCallback((node: HTMLImageElement | null) => {
    const animation = onOpen?.(node);
    if (animation) active.current.push(animation);
  }, [onOpen]);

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

  // Read both transforms before writing either one. Wheel and pointer input
  // cancel interpolation and remain directly coupled to the gesture.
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
  return { open, cancel, zoom };
}
