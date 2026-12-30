'use client';

/** Atelier's Android app: how to install it from a browser, and its server and version inside it. */
import { useEffect, useState } from 'react';

import { ArrowLeftRight, Download, Smartphone } from 'lucide-react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import {
  ANDROID_APP,
  ANDROID_APP_FAILED,
  ANDROID_APP_FILE,
  androidAppProgress,
  INSTALL_BY_HAND,
  switchServer,
  useAndroidAppFile,
  useAndroidAppStatus,
  useAndroidAppUpdate,
  useInsideAndroidApp,
  type AndroidAppUpdate,
} from '@/workbench/android-app';

export function AndroidAppSettings() {
  const insideApp = useInsideAndroidApp();
  // The page is rendered before there is a browser, which knows its address.
  const [server, setServer] = useState<URL | null>(null);
  useEffect(() => setServer(new URL(window.location.origin)), []);
  return (
    <SettingsGroup data-testid="android-app">
      {insideApp ? <AppRows server={server?.host} /> : <InstallRow server={server?.origin} />}
    </SettingsGroup>
  );
}

function InstallRow({ server = '' }: { server?: string }) {
  const included = useAndroidAppFile();
  return (
    <SettingRow
      label={ANDROID_APP}
      description={included === false ? 'Not included in this build' : 'Runs in its own window and stays open in the background'}
    >
      {included && <>
        <Button size="sm" variant="primary" asChild>
          <a href={ANDROID_APP_FILE} download><Download aria-hidden="true" /> Download</a>
        </Button>
        <Button size="sm" variant="outline" asChild>
          <a href={`atelier://connect?url=${encodeURIComponent(server)}`}><Smartphone aria-hidden="true" /> Open in app</a>
        </Button>
      </>}
    </SettingRow>
  );
}

function about(update: AndroidAppUpdate): string {
  if (update.downloading) return androidAppProgress(update);
  if (update.failed) return ANDROID_APP_FAILED;
  return update.byHand ? `A new version is available. ${INSTALL_BY_HAND}` : 'A new version is available';
}

function AppRows({ server }: { server?: string }) {
  const status = useAndroidAppStatus();
  const update = useAndroidAppUpdate();
  return <>
    <SettingRow label="Current server" description={server}>
      <Button size="sm" variant="outline" onClick={switchServer}>
        <ArrowLeftRight aria-hidden="true" /> Switch server
      </Button>
    </SettingRow>
    <SettingRow label={ANDROID_APP} description={update ? about(update) : status && `Version ${status.version}`}>
      {update?.downloading && <Button size="sm" variant="primary" loading>Updating…</Button>}
      {update && !update.downloading && (
        <Button size="sm" variant="primary" asChild>
          <a href={ANDROID_APP_FILE}><Download aria-hidden="true" /> {update.failed ? 'Try again' : 'Update'}</a>
        </Button>
      )}
    </SettingRow>
  </>;
}
