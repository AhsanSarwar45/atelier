"use client";

/**
 * The notice, inside Atelier's Android app, that the server has a newer version
 * of the app.
 *
 * It works as the server's own update notice does (update-banner.tsx). The app
 * belongs to one phone, so a skipped version is kept on that phone.
 */

import { useState } from "react";

import { RefreshCw } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Spinner } from "@/components/ui/spinner";
import { SkipVersion, UpdateDetails, UpdateError, UpdateNotice, UpdateOffer } from "@/components/update-notice";
import { ANDROID_APP, ANDROID_APP_FILE, ANDROID_APP_FAILED, androidAppProgress, INSTALL_BY_HAND, useAndroidAppUpdate } from "@/workbench/android-app";

const SKIPPED = "atelier.android-app-skipped";

export function AndroidAppUpdateBanner() {
  const update = useAndroidAppUpdate();
  const [dismissed, setDismissed] = useState(false);
  if (!update || dismissed || localStorage.getItem(SKIPPED) === String(update.latest)) return null;

  return (
    <UpdateNotice data-testid="android-app-update-banner" onDismiss={() => setDismissed(true)} busy={update.downloading}>
      <UpdateOffer
        name={ANDROID_APP}
        latest={update.latest}
        running={update.running}
        actions={
          <>
            {update.downloading ? (
              <Button mode="link" variant="success" size="xs" disabled>
                <Spinner size="2xs" />
                Updating…
              </Button>
            ) : (
              <Button asChild mode="link" variant="success" size="xs">
                <a href={ANDROID_APP_FILE}>
                  <RefreshCw className="size-3" aria-hidden="true" />
                  {update.failed ? "Try again" : "Update"}
                </a>
              </Button>
            )}
            {!update.downloading && (
              <SkipVersion
                onClick={() => {
                  localStorage.setItem(SKIPPED, String(update.latest));
                  setDismissed(true);
                }}
              />
            )}
            <UpdateDetails href="/settings?section=android-app" />
          </>
        }
      >
        {update.byHand && <p className="text-xs text-t-muted">{INSTALL_BY_HAND}</p>}
        {update.failed && <UpdateError>{ANDROID_APP_FAILED}</UpdateError>}
        {update.downloading && (
          <div className="pt-1">
            <Progress
              value={update.progress === null ? undefined : update.progress * 100}
              indeterminate={update.progress === null}
              size="sm"
              aria-label={ANDROID_APP}
            />
            <p className="mt-1 text-xs tabular-nums text-t-muted">{androidAppProgress(update)}</p>
          </div>
        )}
      </UpdateOffer>
    </UpdateNotice>
  );
}
