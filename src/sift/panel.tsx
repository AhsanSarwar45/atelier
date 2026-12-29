/** What stands beside the video, or below it on a phone: its chats and its transcript. */
'use client';

import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';

import { MessageSquare, ScrollText, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';

export const PANELS = [
  { id: 'chat', label: 'Chat', icon: MessageSquare },
  { id: 'transcript', label: 'Transcript', icon: ScrollText },
] as const;
export type PanelId = (typeof PANELS)[number]['id'];

const named = (text: string | null): PanelId | null => PANELS.find(({ id }) => id === text)?.id ?? null;

/** The open panel, which the address names. It changes in the frame of the press. */
export function usePanel(params: URLSearchParams) {
  const [open, setOpen] = useState(() => named(params.get('panel')));
  /** The button that opened it gets the focus back. */
  const from = useRef<HTMLElement | null>(null);
  const pressed = useRef(false);
  const show = useCallback((next: PanelId | null, button?: HTMLElement) => {
    if (button) from.current = button;
    pressed.current = !!button;
    setOpen(next);
    const address = new URL(window.location.href);
    if (next) address.searchParams.set('panel', next);
    else address.searchParams.delete('panel');
    window.history.replaceState(null, '', address);
  }, []);
  const close = useCallback(() => {
    show(null);
    from.current?.focus({ preventScroll: true });
  }, [show]);

  // Another video keeps the panel open, and its address says so.
  useEffect(() => {
    setOpen((now) => {
      if (now && !new URLSearchParams(window.location.search).get('panel')) queueMicrotask(() => show(now));
      return now;
    });
  }, [params, show]);
  /** Whether the user has just opened it, so that its input takes the focus; answers yes once. A touch screen would open its keyboard. */
  const takeFocus = useCallback(() => {
    const take = pressed.current && window.matchMedia('(pointer: fine)').matches;
    pressed.current = false;
    return take;
  }, []);
  return { open, show, close, takeFocus };
}

export function PanelButtons({ open, show, close }: ReturnType<typeof usePanel>) {
  return (
    <div className="flex gap-2">
      {PANELS.map(({ id, label, icon: Icon }) => (
        <Button key={id} variant="outline" size="sm" aria-expanded={open === id} onClick={(event) => (open === id ? close() : show(id, event.currentTarget))} className={cn(open === id && 'bg-accent text-accent-foreground')}>
          <Icon aria-hidden="true" />
          {label}
        </Button>
      ))}
    </div>
  );
}

export function SidePanel({ open, show, close, hidden, children }: ReturnType<typeof usePanel> & { /** Kept as it is, but not shown. */ hidden: boolean; children: Record<PanelId, ReactNode> }) {
  if (!open) return null;
  const onKeyDown = (event: KeyboardEvent) => {
    // An open menu in the panel closes first.
    if (event.key !== 'Escape' || event.defaultPrevented || !event.currentTarget.contains(event.target as Node)) return;
    event.preventDefault();
    close();
  };
  return (
    <aside
      aria-label={PANELS.find(({ id }) => id === open)?.label}
      onKeyDown={onKeyDown}
      className={cn(
        'absolute inset-x-0 bottom-0 top-[--player-height] z-10 flex min-h-0 flex-col border-t border-t-default bg-surface-base lg:static lg:w-[26rem] lg:shrink-0 lg:border-l lg:border-t-0 lg:border-l-default xl:w-[28rem]',
        hidden && 'invisible',
      )}
    >
      <Tabs value={open} onValueChange={(next) => show(named(next))} className="flex min-h-0 flex-1 flex-col">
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
            <Button variant="ghost" size="icon" mode="icon" className="size-8" aria-label="Close" onClick={close}>
              <X aria-hidden="true" />
            </Button>
          </Tooltip>
        </div>
        <TabsContent key={open} value={open} tabIndex={-1} className="mt-0 flex min-h-0 flex-1 flex-col focus-visible:outline-none">
          {children[open]}
        </TabsContent>
      </Tabs>
    </aside>
  );
}
