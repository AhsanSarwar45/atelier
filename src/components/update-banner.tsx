"use client";

/**
 * The notice that an update is waiting.
 *
 * It offers three things: take the update, skip this version, or put the
 * notice away for now. Skipping is the one that lasts — it is kept by the
 * server, so the same version stays quiet on the phone as well, and a newer
 * release notifies again (routes/update_settings.rs). Dismissing is only for
 * this page: the notice comes back on the next load, which is what it is for.
 *
 * How far the update has got is read from `useUpdateRun`, the same hook the
 * About section reads, so a bar here cannot disagree with the bar there.
 */

import { useState, useEffect, useCallback } from "react";

import { RefreshCw } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Spinner } from "@/components/ui/spinner";
import { SkipVersion, UpdateDetails, UpdateError, UpdateNotice, UpdateOffer } from "@/components/update-notice";
import * as api from "@/lib/api";
import { howFar, inWords, useUpdateRun, whatTheServerSaid } from "@/lib/update-run";

export function UpdateBanner() {
  const [info, setInfo] = useState<api.VersionCheckResponse | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [skipping, setSkipping] = useState(false);
  const [skipTrouble, setSkipTrouble] = useState<string | null>(null);
  const { run, start, busy } = useUpdateRun();

  useEffect(() => {
    let mounted = true;

    const check = async () => {
      try {
        const data = await api.version.check();
        if (mounted) setInfo(data);
      } catch {
        // Silently ignore — version check is non-critical
      }
    };

    check();
    const interval = setInterval(check, 3600_000); // Re-check every hour
    return () => {
      mounted = false;
      clearInterval(interval);
    };
  }, []);

  const skip = useCallback(async () => {
    if (!info?.latest) return;
    setSkipping(true);
    setSkipTrouble(null);
    try {
      await api.saveUpdateSettings({ skippedVersion: info.latest });
      setDismissed(true);
    } catch (why) {
      setSkipTrouble(whatTheServerSaid(why));
    } finally {
      setSkipping(false);
    }
  }, [info?.latest]);

  // A version the user has already said no to is not news. The server keeps
  // that answer, so this stays quiet on every device rather than only the one
  // the skip was pressed on.
  const skipped = info?.latest != null && info.latest === info.skipped_version;
  if (!info?.update_available || skipped || dismissed) return null;

  const far = howFar(run);
  const canUpdate = info.install_method === "homebrew" || Boolean(info.asset_url);
  const failed = run.phase === "failed";

  return (
    <UpdateNotice data-testid="update-banner" onDismiss={() => setDismissed(true)} busy={busy}>
      <UpdateOffer
        latest={info.latest}
        running={info.current}
        actions={
          <>
            {canUpdate && (
              <Button
                mode="link"
                variant="success"
                size="xs"
                onClick={() => void start()}
                disabled={busy}
              >
                {busy ? (
                  <Spinner size="2xs" />
                ) : (
                  <RefreshCw className="size-3" aria-hidden="true" />
                )}
                {failed ? "Try again" : busy ? "Updating…" : "Update & Restart"}
              </Button>
            )}
            {!busy && (
              <SkipVersion
                onClick={() => void skip()}
                disabled={skipping || !info.latest}
                data-testid="update-skip"
              />
            )}
            <UpdateDetails href="/settings?section=updates" />
          </>
        }
      >
        {failed && run.failed && <UpdateError data-testid="update-error">{run.failed}</UpdateError>}
        {skipTrouble && <UpdateError data-testid="update-skip-error">{skipTrouble}</UpdateError>}
        {run.phase !== "idle" && !failed && (
          <div className="pt-1" data-testid="update-progress">
            <Progress value={far ?? undefined} indeterminate={far === null} size="sm" pace="steady" />
            <p className="mt-1 break-words text-xs text-t-muted">{inWords(run)}</p>
          </div>
        )}
      </UpdateOffer>
    </UpdateNotice>
  );
}
