/**
 * The settings screen: its pages, with the open one in the address.
 *
 * `/settings?section=<page>&tab=<tab>` is pushed when a page or tab is
 * pressed, so Back steps between them and a link opens the one it names. No
 * `section` at all is the menu on a phone and the first page on a wide screen
 * (bw-2t1c.2). `find` scrolls to one setting, `connector` opens the sheet of
 * one connector, and `project` is the project the settings were opened from,
 * which its pages link back to. The pages are listed in settings-map.ts, which
 * also redirects the addresses of older versions.
 */
'use client';

import { Suspense, useCallback, useEffect, useMemo } from 'react';

import { useSearchParams } from 'next/navigation';

import { useAppPage } from '@/components/settings/app-page';
import { changedAddress, movedAddress } from '@/components/settings/settings-map';
import { SettingsScreen } from '@/components/settings/settings-screen';
import { useRouter } from '@/hooks/use-router';
import { stepsOut } from '@/lib/address';

function Settings() {
  const router = useRouter();
  const params = useSearchParams();
  const moved = useMemo(() => movedAddress('app', params), [params]);
  const here = moved ?? params;
  useEffect(() => {
    if (moved) router.replace(`/settings?${moved}`);
  }, [router, moved]);

  /** Changes some parts of the address, keeping the rest; pushed so Back undoes it. */
  const patch = useCallback(
    (changes: Record<string, string | null | undefined>) => {
      const q = changedAddress(here, changes).toString();
      router.push(q ? `/settings?${q}` : '/settings');
    },
    [router, here],
  );
  // What a page was looking at is that page's, not the next one's.
  const go = (section: string | null, tab?: string, find?: string) => patch({ section, tab, find, account: null, item: null, connector: null });
  const page = useAppPage(here, patch);

  return (
    <SettingsScreen
      {...page}
      title="Settings"
      backHref="/"
      // Every page and tab pushed an entry; the arrow steps over all of
      // them to the page the user opened settings from.
      backSteps={() => stepsOut((url) => url.pathname !== '/settings' && !url.pathname.startsWith('/settings/'), 1)}
      onOpen={(id) => go(id)}
      onHit={(hit) => go(hit.page, hit.tab, hit.find)}
    />
  );
}

export default function SettingsPage() {
  return (
    <Suspense fallback={null}>
      <Settings />
    </Suspense>
  );
}
