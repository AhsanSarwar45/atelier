'use client';

/**
 * A provider CLI's update in Dependencies settings: the version it is on, the
 * latest one, and the buttons to update or skip it. The CLI's name and its
 * versions are the server's to say.
 */

import { RefreshCw } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Progress } from '@/components/ui/progress';
import { Spinner } from '@/components/ui/spinner';
import { waitsFor, type ProviderUpdate } from '@/lib/provider-updates';

export function CheckForUpdates({ checking, failed, onCheck }: { checking: boolean; failed: boolean; onCheck: () => void }) {
  return (
    <div className="flex flex-wrap items-center justify-end gap-x-3 gap-y-1">
      {failed && !checking && (
        <p role="alert" className="text-xs text-danger">
          Couldn&rsquo;t check for updates. Try again.
        </p>
      )}
      <Button size="sm" variant="outline" onClick={onCheck} disabled={checking}>
        {checking ? <Spinner size="inherit" /> : <RefreshCw aria-hidden="true" />}
        Check for updates
      </Button>
    </div>
  );
}

export function ProviderUpdateRow({
  row,
  refused,
  onUpdate,
  onSkip,
}: {
  row: ProviderUpdate;
  /** Why the server refused the last button press. */
  refused?: string;
  onUpdate: () => void;
  onSkip: (version: string | null) => void;
}) {
  const { phase, version, failed } = row.run;
  const waiting = row.updateAvailable && row.latest !== null;
  const skipped = waiting && row.skippedVersion === row.latest;
  const running = phase === 'running';
  const password = waitsFor(row);
  const trouble = running ? null : (refused ?? (phase === 'failed' ? failed : null));

  return (
    <div data-testid={`provider-update-${row.provider}`} className="mt-2 space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
        <div className="min-w-0 text-xs text-t-muted" role="status">
          {running ? (
            <>
              <span className="text-t-secondary">Updating {row.name}…</span>
              {password && <span className="block">{password}</span>}
            </>
          ) : waiting ? (
            <>
              <span className="text-t-secondary">{skipped ? `Skipped v${row.latest}` : 'Update available'}</span>
              {row.installed && (
                <span className="break-all tabular-nums">
                  {' · '}v{row.installed}{skipped ? ' installed' : ` → v${row.latest}`}
                </span>
              )}
            </>
          ) : phase === 'done' ? (
            <span className="text-t-secondary">
              {row.name} updated to v{version ?? row.installed}
            </span>
          ) : row.error ? (
            <span className="break-words">Couldn&rsquo;t check for updates. {row.error}</span>
          ) : (
            <span>Up to date{row.installed && ` · v${row.installed}`}</span>
          )}
        </div>
        {waiting && !running && (
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="dim"
              onClick={() => onSkip(skipped ? null : row.latest)}
              aria-label={skipped ? `Stop skipping ${row.name} v${row.latest}` : `Skip ${row.name} v${row.latest}`}
            >
              {skipped ? 'Stop skipping' : 'Skip'}
            </Button>
            <Button size="sm" variant="primary" onClick={onUpdate} aria-label={`Update ${row.name} to v${row.latest}`}>
              {trouble ? 'Try again' : 'Update'}
            </Button>
          </div>
        )}
      </div>
      {running && <Progress indeterminate size="sm" pace="steady" aria-label={`Updating ${row.name}`} />}
      {trouble && (
        <p role="alert" className="break-words text-xs text-danger">
          {trouble}
        </p>
      )}
    </div>
  );
}
