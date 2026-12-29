"use client";

/**
 * The notice that provider CLI updates are available.
 *
 * It works as the app's own update notice does (update-banner.tsx), with one
 * row for each CLI. The server names the CLIs and keeps the skipped versions,
 * so a skip silences every device. Dismissing hides the versions listed now,
 * on this page only; a newer one shows the notice again.
 */

import { useState } from "react";

import Link from "next/link";

import { Check, Download, RefreshCw, X } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/notice";
import { Panel } from "@/components/ui/panel";
import { Progress } from "@/components/ui/progress";
import { isOffered, useProviderUpdates, waitsFor, type ProviderUpdate } from "@/lib/provider-updates";

const versionKey = (row: ProviderUpdate) => `${row.provider} ${row.run.phase === "done" ? row.run.version : row.latest}`;

export function ProviderUpdateBanner() {
  const { rows, followed, refused, start, skip } = useProviderUpdates();
  const [dismissed, setDismissed] = useState<string[]>([]);

  // A finished update stays until it is dismissed, but only in a window that
  // saw it run: the server remembers its result until it restarts.
  const followedHere = (row: ProviderUpdate) =>
    followed[row.provider] && (row.run.phase === "running" || row.run.phase === "done");
  const shown = rows.filter((row) => (isOffered(row) || followedHere(row)) && !dismissed.includes(versionKey(row)));
  if (shown.length === 0) return null;

  return (
    <Notice>
      <Panel tone="overlay" inset="none" data-testid="provider-update-banner" className="border-success/30 p-4">
        <div className="flex items-start gap-3">
          <Download className="size-5 shrink-0 text-success" aria-hidden="true" />
          <div className="min-w-0 flex-1 space-y-3">
            {shown.map((row) => (
              <ProviderRow
                key={row.provider}
                row={row}
                refused={refused[row.provider]}
                onUpdate={() => void start(row.provider)}
                onSkip={() => void skip(row.provider, row.latest)}
              />
            ))}
            <Button asChild mode="link" variant="dim" underlined="solid" size="xs">
              <Link href="/settings?section=updates&find=Provider%20CLIs">Details</Link>
            </Button>
          </div>
          <Button
            variant="dim"
            mode="icon"
            size="xs"
            onClick={() => setDismissed((was) => [...was, ...shown.map(versionKey)])}
            className="-mr-1 -mt-1 size-6 shrink-0"
            aria-label="Dismiss"
          >
            <X className="size-3.5" />
          </Button>
        </div>
      </Panel>
    </Notice>
  );
}

function ProviderRow({
  row,
  refused,
  onUpdate,
  onSkip,
}: {
  row: ProviderUpdate;
  refused?: string;
  onUpdate: () => void;
  onSkip: () => void;
}) {
  const { phase, version, failed } = row.run;

  if (phase === "running") {
    const waiting = waitsFor(row);
    return (
      <div className="space-y-2" role="status">
        <p className="text-sm font-medium text-t-primary">Updating {row.name}…</p>
        {waiting && <p className="text-xs text-t-muted">{waiting}</p>}
        <Progress indeterminate size="sm" pace="steady" aria-label={`Updating ${row.name}`} />
      </div>
    );
  }

  if (phase === "done" && !row.updateAvailable) {
    return (
      <p className="flex items-start gap-1.5 text-sm font-medium text-t-primary" role="status">
        <Check className="mt-0.5 size-4 shrink-0 text-success" aria-hidden="true" />
        <span className="min-w-0 break-words">
          {row.name} updated to v{version ?? row.installed}
        </span>
      </p>
    );
  }

  const trouble = refused ?? (phase === "failed" ? failed : null);
  return (
    <div className="space-y-1">
      <p className="text-sm font-medium text-t-primary">
        {row.name} update available: <span className="break-all tabular-nums">v{row.latest}</span>
      </p>
      {row.installed && (
        <p className="text-xs text-t-muted">
          You&rsquo;re running <span className="break-all tabular-nums">v{row.installed}</span>
        </p>
      )}
      {trouble && (
        <p className="break-words text-xs text-danger" role="alert">
          {trouble}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 pt-1">
        <Button
          mode="link"
          variant="success"
          size="xs"
          onClick={onUpdate}
          aria-label={trouble ? `Try updating ${row.name} again` : `Update ${row.name}`}
        >
          <RefreshCw className="size-3" aria-hidden="true" />
          {trouble ? "Try again" : "Update"}
        </Button>
        <Button mode="link" variant="dim" size="xs" onClick={onSkip} aria-label={`Skip ${row.name} v${row.latest}`}>
          Skip this version
        </Button>
      </div>
    </div>
  );
}
