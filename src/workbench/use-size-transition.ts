'use client';

import { useLayoutEffect, useRef } from 'react';

import { motionAllowed, motionDuration } from '@/lib/interaction-motion';

/** Let adjacent controls move with a changing label. A second change starts
 * at the size on screen, including during the short wait for a new status. */
export function useSizeTransition<T extends HTMLElement>(
  axis: 'height' | 'width', value: unknown,
  { delay = 0, scope, duration = motionDuration.exit }: { delay?: number; scope?: unknown; duration?: number } = {},
) {
  const ref = useRef<T>(null);
  const previous = useRef<{ size: number; scope: unknown }>();
  const playing = useRef<Animation>();
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node?.animate) {
      previous.current = undefined;
      return;
    }
    const last = previous.current;
    const from = playing.current ? node.getBoundingClientRect()[axis] : last?.size;
    playing.current?.cancel();
    playing.current = undefined;
    const to = node.getBoundingClientRect()[axis];
    previous.current = { size: to, scope };
    if (last?.scope !== scope || from === undefined || from === to || !motionAllowed()) return;
    const animation = node.animate(
      [{ [axis]: from + 'px', overflow: 'clip' }, { [axis]: to + 'px', overflow: 'clip' }],
      { duration, delay, fill: 'backwards', easing: 'cubic-bezier(.2,.75,.2,1)' },
    );
    playing.current = animation;
    animation.onfinish = () => {
      if (playing.current === animation) playing.current = undefined;
    };
  }, [axis, value, delay, scope, duration]);
  return ref;
}
