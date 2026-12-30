"use client";

/**
 * The notice, inside Atelier's Android app, that the server has a newer version
 * of the app.
 *
 * It works as the app's own update notice does (update-banner.tsx). The app
 * belongs to one phone, so a skipped version is kept on that phone.
 */

import { useState } from "react";

import { RefreshCw } from "lucide-react";

import { Button } from "@/components/ui/button";
import { SkipVersion, UpdateDetails, UpdateNotice, UpdateOffer } from "@/components/update-notice";
import { ANDROID_APP, ANDROID_APP_FILE, useAndroidAppUpdate } from "@/workbench/android-app";

const SKIPPED = "atelier.android-app-skipped";

export function AndroidAppUpdateBanner() {
  const update = useAndroidAppUpdate();
  const [dismissed, setDismissed] = useState(false);
  if (!update || dismissed || localStorage.getItem(SKIPPED) === String(update.latest)) return null;

  return (
    <UpdateNotice data-testid="android-app-update-banner" onDismiss={() => setDismissed(true)}>
      <UpdateOffer
        name={ANDROID_APP}
        latest={update.latest}
        running={update.running}
        actions={
          <>
            <Button asChild mode="link" variant="success" size="xs">
              <a href={ANDROID_APP_FILE}>
                <RefreshCw className="size-3" aria-hidden="true" />
                Update
              </a>
            </Button>
            <SkipVersion
              onClick={() => {
                localStorage.setItem(SKIPPED, String(update.latest));
                setDismissed(true);
              }}
            />
            <UpdateDetails href="/settings?section=android-app" />
          </>
        }
      />
    </UpdateNotice>
  );
}
