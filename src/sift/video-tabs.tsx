/** What Sift knows about a video, one part at a time. */
'use client';

import { useCallback, useRef, useState, type RefObject } from 'react';

import { useSearchParams } from 'next/navigation';

import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import type { Video } from '@/sift/api';
import { Claims, hasOverview, Overview, Score, Sources } from '@/sift/details';
import type { Player } from '@/sift/player/player';

const TABS = [
  { id: 'overview', label: 'Overview', has: hasOverview, many: () => 0 },
  { id: 'claims', label: 'Claims', has: (video: Video) => video.claims.length > 0 || video.score !== null, many: (video: Video) => video.claims.length },
  { id: 'sources', label: 'Sources', has: (video: Video) => video.sources.length > 0, many: (video: Video) => video.sources.length },
  { id: 'score', label: 'Score', has: (video: Video) => video.score !== null, many: () => 0 },
] as const;
export type TabId = (typeof TABS)[number]['id'];

const named = (text: string | null): TabId | null => TABS.find(({ id }) => id === text)?.id ?? null;

/** The open tab, which the address names. Another video begins with its overview. */
export function useTab() {
  const params = useSearchParams();
  const id = params.get('id');
  const [chosen, setChosen] = useState<{ id: string | null; tab: TabId } | null>(null);
  const area = useRef<HTMLElement>(null);
  const tab = chosen?.id === id ? chosen.tab : (named(params.get('tab')) ?? 'overview');
  const show = useCallback(
    (next: TabId, from: 'tabs' | 'elsewhere' = 'tabs') => {
      setChosen({ id, tab: next });
      const address = new URL(window.location.href);
      if (next === 'overview') address.searchParams.delete('tab');
      else address.searchParams.set('tab', next);
      window.history.replaceState(null, '', address);
      const list = area.current?.querySelector('[role=tablist]');
      if (!area.current || !list) return;
      // The new tab begins at its top, also when the old one was scrolled.
      const scrolled = area.current.getBoundingClientRect().top < list.getBoundingClientRect().top - 1;
      if (from === 'elsewhere') {
        const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
        area.current.scrollIntoView({ block: 'start', behavior: still ? 'auto' : 'smooth' });
        list.querySelector<HTMLElement>(`[data-tab=${next}]`)?.focus({ preventScroll: true });
      } else if (scrolled) area.current.scrollIntoView({ block: 'start' });
    },
    [id],
  );
  return { tab, show, area };
}

interface VideoTabsProps {
  video: Video;
  player: Player;
  tab: TabId;
  show: (tab: TabId) => void;
  area: RefObject<HTMLElement>;
  onSeek: (at: number) => void;
}

export function VideoTabs({ video, player, tab, show, area, onSeek }: VideoTabsProps) {
  const tabs = TABS.filter(({ has }) => has(video));
  if (tabs.length === 0) return null;
  const open = tabs.find(({ id }) => id === tab)?.id ?? tabs[0].id;
  const content = {
    overview: () => <Overview video={video} player={player} onSeek={onSeek} />,
    claims: () => <Claims player={player} claims={video.claims} checked={video.claimsChecked} onSeek={onSeek} />,
    sources: () => <Sources video={video} />,
    score: () => <Score video={video} onSeek={onSeek} />,
  }[open];
  if (tabs.length === 1) return content();
  return (
    <section ref={area} aria-label="About this video" className="scroll-mt-[--player-height] lg:scroll-mt-0">
      <Tabs value={open} onValueChange={(next) => show(named(next) ?? 'overview')}>
        <div className="sticky top-[--player-height] z-10 -mx-4 border-b border-b-default bg-surface-base px-4 lg:top-0 [@container_page_(min-width:48rem)]:mx-0 [@container_page_(min-width:48rem)]:px-0">
          <TabsList variant="underline" aria-label="About this video" className="-ml-3 h-11">
            {tabs.map(({ id, label, many }) => (
              <TabsTrigger key={id} value={id} data-tab={id}>
                {label}
                {many(video) > 0 && <span className="text-xs tabular-nums text-t-tertiary">{many(video)}</span>}
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        <TabsContent key={open} value={open} className="mt-0 pt-5 duration-200 animate-in fade-in focus-visible:outline-none motion-reduce:animate-none">
          {content()}
        </TabsContent>
      </Tabs>
    </section>
  );
}
