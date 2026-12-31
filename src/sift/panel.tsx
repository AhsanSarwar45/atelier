/** What stands beside the video, or below it on a phone: its chats and its transcript. */
'use client';

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';

import { MessageSquare, ScrollText, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip } from '@/components/ui/tooltip';
import { animateAction, motionAllowed } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import type { ChangeAddress } from '@/sift/paths';

export const PANELS = [
  { id: 'chat', label: 'Chat', icon: MessageSquare },
  { id: 'transcript', label: 'Transcript', icon: ScrollText },
] as const;
export type PanelId = (typeof PANELS)[number]['id'];

const named = (text: string | null): PanelId | null => PANELS.find(({ id }) => id === text)?.id ?? null;

/** The open panel, which the address names. It changes in the frame of the press. */
export function usePanel(params: URLSearchParams, onAddress: ChangeAddress) {
  const [open, setOpen] = useState(() => named(params.get('panel')));
  /** The button that opened it gets the focus back. */
  const from = useRef<HTMLElement | null>(null);
  const pressed = useRef(false);
  const [animate, setAnimate] = useState(false);
  const show = useCallback((next: PanelId | null, button?: HTMLElement, pointer = false) => {
    setAnimate(pointer && motionAllowed());
    if (button) from.current = button;
    pressed.current = !!button;
    setOpen(next);
    onAddress((address) => (next ? address.set('panel', next) : address.delete('panel')));
  }, [onAddress]);
  const close = useCallback((pointer = false) => {
    show(null, undefined, pointer);
    from.current?.focus({ preventScroll: true });
  }, [show]);

  // Another video keeps the panel open, and its address says so.
  useEffect(() => {
    setOpen((now) => {
      if (now && !params.get('panel')) queueMicrotask(() => show(now));
      return now;
    });
  }, [params, show]);
  /** Whether the user has just opened it, so that its input takes the focus; answers yes once. A touch screen would open its keyboard. */
  const takeFocus = useCallback(() => {
    const take = pressed.current && window.matchMedia('(pointer: fine)').matches;
    pressed.current = false;
    return take;
  }, []);
  return { open, show, close, takeFocus, animate };
}

export function PanelButtons({ open, show, close, className }: ReturnType<typeof usePanel> & { /** On each button. */ className?: string }) {
  return (
    <div role="group" aria-label="Panels" className="flex min-w-0 gap-2">
      {PANELS.map(({ id, label, icon: Icon }) => (
        <Button key={id} variant="outline" size="sm" data-player-layout="panel" aria-expanded={open === id}
          onClick={(event) => (open === id ? close(event.detail > 0) : show(id, event.currentTarget, event.detail > 0))} className={cn(className, open === id && 'bg-accent text-accent-foreground')}>
          <Icon aria-hidden="true" />
          {label}
        </Button>
      ))}
    </div>
  );
}

export function SidePanel({ open, show, close, animate, hidden, children }: ReturnType<typeof usePanel> & { /** Kept as it is, but not shown. */ hidden: boolean; children: Record<PanelId, ReactNode> }) {
  const panel = useRef<HTMLElement>(null);
  const [previous, setPrevious] = useState<PanelId | null>(null);
  const visible = open ?? (animate && !hidden ? previous : null);
  useLayoutEffect(() => {
    const node = panel.current;
    if (!node) return;
    node.inert = !open;
    if (open || !animate || hidden || !motionAllowed()) setPrevious(open);
    if (!animate || hidden || !motionAllowed()) return;
    // The same breakpoint places the panel and sets its direction of travel.
    const start = { translate: 'var(--panel-offset, 0 24px)', opacity: 0 };
    const end = { translate: '0 0', opacity: 1 };
    const effect = animateAction(node, 'video-panel', open ? [start, end] : [end, start], 220);
    if (!open && effect) {
      // The panel is out of layout and inert as soon as focus returns.
      effect.addEventListener('finish', () => setPrevious(null), { once: true });
    }
    if (!open && !effect) setPrevious(null);
    return () => effect?.cancel();
  }, [animate, hidden, open, visible]);

  if (!visible) return null;
  const onKeyDown = (event: KeyboardEvent) => {
    // An open menu in the panel closes first.
    if (event.key !== 'Escape' || event.defaultPrevented || !event.currentTarget.contains(event.target as Node)) return;
    event.preventDefault();
    close();
  };
  return (
    <aside
      ref={panel}
      aria-hidden={!open || undefined}
      aria-label={PANELS.find(({ id }) => id === visible)?.label}
      onKeyDown={onKeyDown}
      className={cn(
        'absolute inset-x-0 bottom-0 top-[--player-height] z-10 flex min-h-0 flex-col border-t border-t-default bg-surface-base lg:static lg:w-[26rem] lg:shrink-0 lg:border-l lg:border-t-0 lg:border-l-default lg:[--panel-offset:32px_0] xl:w-[28rem]',
        !open && 'pointer-events-none opacity-0 lg:absolute lg:inset-y-0 lg:left-auto',
        hidden && 'invisible',
      )}
    >
      <Tabs value={visible} onValueChange={(next) => show(named(next))} className="flex min-h-0 flex-1 flex-col">
        <div className="flex h-11 shrink-0 items-center justify-between border-b border-b-default pr-1.5">
          <TabsList variant="strip" className="h-full border-b-0 bg-transparent">
            {PANELS.map(({ id, label, icon: Icon }) => (
              <TabsTrigger key={id} value={id} className="px-3 text-sm">
                <Icon aria-hidden="true" />
                {label}
              </TabsTrigger>
            ))}
          </TabsList>
          <Tooltip label="Close">
            <Button variant="ghost" size="icon" mode="icon" className="size-8" aria-label="Close" data-player-layout="panel" onClick={(event) => close(event.detail > 0)}>
              <X aria-hidden="true" />
            </Button>
          </Tooltip>
        </div>
        <TabsContent key={visible} value={visible} tabIndex={-1} className="mt-0 flex min-h-0 flex-1 flex-col focus-visible:outline-none">
          {children[visible]}
        </TabsContent>
      </Tabs>
    </aside>
  );
}
