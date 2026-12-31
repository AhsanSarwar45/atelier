'use client';

import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { motionAllowed, motionDuration } from '@/lib/interaction-motion';

/**
 * A section next to the transcript. Mounting a chat shows its initial layout
 * immediately. Only changes within that chat animate. Retain the real content
 * until the exit ends so controls keep their position and cannot be used twice.
 */
export function ChatSection({ children, onResize, onClosed }: {
  children: ReactNode;
  onResize?: (delta: number) => void;
  onClosed?: () => void;
}) {
  const open = !!children;
  const previous = useRef(children);
  const wasOpen = useRef(open);
  const box = useRef<HTMLDivElement>(null);
  const [closed, setClosed] = useState(!open);
  const callbacks = useRef({ onResize, onClosed });
  useLayoutEffect(() => {
    callbacks.current = { onResize, onClosed };
    if (open) previous.current = children;
  });

  useLayoutEffect(() => {
    const node = box.current;
    if (!node || wasOpen.current === open) return;
    wasOpen.current = open;
    node.inert = !open;
    if (open) setClosed(false);

    const content = node.firstElementChild as HTMLElement;
    const full = content.offsetHeight;
    const from = node.style.height ? node.offsetHeight : open ? 0 : full;
    const to = open ? full : 0;
    let height = from;
    let frame = 0;
    const draw = (next: number) => {
      // Use whole pixels for the same precision as the scrolling pane.
      node.style.height = next + 'px';
      node.style.opacity = String(full ? next / full : 1);
      if (height !== next) callbacks.current.onResize?.(next - height);
      height = next;
    };
    const finish = () => {
      draw(to);
      if (open) {
        node.style.height = '';
        node.style.opacity = '';
      } else {
        previous.current = null;
        setClosed(true);
        callbacks.current.onClosed?.();
      }
    };
    if (!motionAllowed() || from === to) {
      finish();
      return;
    }
    const start = performance.now();
    const tick = (now: number) => {
      const elapsed = Math.max(0, now - start) / motionDuration.exit;
      if (elapsed >= 1) return finish();
      draw(Math.round(to + (from - to) * (1 - elapsed) ** 3));
      frame = requestAnimationFrame(tick);
    };
    draw(from);
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [open]);

  if (!open && closed) return null;
  return (
    <div ref={box} className="shrink-0 overflow-clip" aria-hidden={!open || undefined}>
      <div className="flow-root">{children || previous.current}</div>
    </div>
  );
}
