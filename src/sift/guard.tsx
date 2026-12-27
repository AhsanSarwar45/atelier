/** Shows a page of Sift once it is known to be enabled, and loads none of it before. */
'use client';

import { Suspense, useEffect, useState, type ComponentType, type ReactNode } from 'react';

import Link from 'next/link';

import { MonitorPlay } from 'lucide-react';

import { BackLink } from '@/components/back-link';
import { Shell } from '@/components/shell';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { stepsOut } from '@/lib/address';
import { PRODUCT_NAME } from '@/lib/identity';
import { why } from '@/sift/ask';
import { useSift } from '@/sift/switch';

export const SETTINGS = '/settings?section=sift';

/** The way out of Sift, over every section and video that was opened in it. */
export const LeaveSift = () => <BackLink href="/" steps={() => stepsOut((url) => !url.pathname.startsWith('/sift'), 1)} />;

export const Loading = () => (
  <div className="flex flex-1 items-center justify-center py-16 text-t-muted">
    <Spinner label="Loading…" />
  </div>
);

export const OpenSettings = () => (
  <Button variant="outline" size="sm" asChild>
    <Link href={SETTINGS}>Open settings</Link>
  </Button>
);

function Outside({ children }: { children: ReactNode }) {
  useEffect(() => {
    document.title = `Sift | ${PRODUCT_NAME}`;
  }, []);
  return (
    <Shell
      bar={
        <>
          <LeaveSift />
          <h1 className="truncate text-lg font-semibold">Sift</h1>
        </>
      }
    >
      <main className="flex min-h-0 flex-1 flex-col overflow-y-auto">{children}</main>
    </Shell>
  );
}

/** Loads a page once; a page that was loaded before is drawn at once. */
export function whenEnabled(load: () => Promise<ComponentType>) {
  let loaded: ComponentType | null = null;
  function WhenEnabled() {
    const sift = useSift();
    const { enabled, error } = sift.data;
    const runs = enabled && !error;
    const [Page, setPage] = useState<ComponentType | null>(() => loaded);
    const [failed, setFailed] = useState<string | null>(null);
    const [turn, setTurn] = useState(0);
    useEffect(() => {
      if (!runs || Page) return;
      let here = true;
      load().then(
        (page) => {
          loaded = page;
          if (here) setPage(() => page);
        },
        (reason: unknown) => here && setFailed(why(reason)),
      );
      return () => {
        here = false;
      };
    }, [runs, Page, turn]);

    if (runs && Page) return <Page />;
    const again = () => {
      setFailed(null);
      setTurn((now) => now + 1);
      sift.refetch();
    };
    if (failed || (sift.error && !sift.loaded)) {
      return (
        <Outside>
          <ReadFailed className="m-4" what="Couldn’t load Sift." why={failed ?? sift.error?.message} onRetry={again} />
        </Outside>
      );
    }
    if (enabled && error) {
      return (
        <Outside>
          <ReadFailed className="m-4" what="Couldn’t start Sift." why={error}>
            <OpenSettings />
          </ReadFailed>
        </Outside>
      );
    }
    if (sift.loaded && !enabled) {
      return (
        <Outside>
          <EmptyState icon={<MonitorPlay />} title="Sift is disabled" className="flex-1">
            <OpenSettings />
          </EmptyState>
        </Outside>
      );
    }
    return (
      <Outside>
        <Loading />
      </Outside>
    );
  }
  return function SiftPage() {
    // The address is read while the page is drawn, which only a browser can do.
    return (
      <Suspense fallback={null}>
        <WhenEnabled />
      </Suspense>
    );
  };
}
