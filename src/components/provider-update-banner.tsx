"use client";

/**
 * The notice that provider CLI updates are available.
 *
 * It works as the app's own update notice does (update-banner.tsx), with one
 * offer for each CLI. The server names the CLIs and keeps the skipped versions,
 * so a skip silences every device. Dismissing hides the versions listed now,
 * on this page only; a newer one shows the notice again.
 */

import { useState } from "react";

import { Check, RefreshCw } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { SkipVersion, UpdateDetails, UpdateError, UpdateNotice, UpdateOffer } from "@/components/update-notice";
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
    <UpdateNotice
      data-testid="provider-update-banner"
      onDismiss={() => setDismissed((was) => [...was, ...shown.map(versionKey)])}
    >
      {shown.map((row) => (
        <ProviderRow
          key={row.provider}
          row={row}
          refused={refused[row.provider]}
          onUpdate={() => void start(row.provider)}
          onSkip={() => void skip(row.provider, row.latest)}
        />
      ))}
      <UpdateDetails href="/settings?section=updates&find=Provider%20CLIs" />
    </UpdateNotice>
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
    <UpdateOffer
      name={row.name}
      latest={row.latest}
      running={row.installed}
      actions={
        <>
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
          <SkipVersion onClick={onSkip} aria-label={`Skip ${row.name} v${row.latest}`} />
        </>
      }
    >
      {trouble && <UpdateError>{trouble}</UpdateError>}
    </UpdateOffer>
  );
}
