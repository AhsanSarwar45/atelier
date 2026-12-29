/** Shows a page of Sift once it is known to be enabled, and loads none of it before. */
'use client';

import { Suspense, useEffect, useState, type ComponentType, type ReactNode } from 'react';

import Link from 'next/link';

import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { why } from '@/sift/ask';
import { Frame, SETTINGS } from '@/sift/bar';
import { useSift } from '@/sift/enabled';
import { Mark } from '@/sift/mark';
import { useTitle } from '@/sift/title';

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

function Outside({ bar, children }: { bar?: boolean; children: ReactNode }) {
  useTitle('Sift');
  return (
    <Frame bar={bar}>
      <main className="flex min-h-0 flex-1 flex-col overflow-y-auto">{children}</main>
    </Frame>
  );
}

/** Loads a page once; a page that was loaded before is drawn at once. `bar` says whether the top bar is drawn while it loads. */
export function whenEnabled<Props extends object>(load: () => Promise<ComponentType<Props>>, bar: (props: Props) => boolean = () => true) {
  let loaded: ComponentType<Props> | null = null;
  function WhenEnabled(props: Props) {
    const sift = useSift();
    const { enabled, error } = sift.data;
    const runs = enabled && !error;
    const [Page, setPage] = useState<ComponentType<Props> | null>(() => loaded);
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

    if (runs && Page) return <Page {...props} />;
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
          <EmptyState icon={<Mark />} title="Sift is disabled" className="flex-1">
            <OpenSettings />
          </EmptyState>
        </Outside>
      );
    }
    return (
      <Outside bar={bar(props)}>
        <Loading />
      </Outside>
    );
  }
  return function SiftPage(props: Props) {
    // The address is read while the page is drawn, which only a browser can do.
    return (
      <Suspense fallback={null}>
        <WhenEnabled {...props} />
      </Suspense>
    );
  };
}
