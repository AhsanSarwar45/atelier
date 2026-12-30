'use client';

/** Atelier's Android app: how to install it from a browser, and its server and version inside it. */
import { useEffect, useState } from 'react';

import { ArrowLeftRight, Download, Smartphone } from 'lucide-react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import {
  ANDROID_APP_FILE,
  ANDROID_APP_VERSION,
  switchServer,
  useAndroidAppFile,
  useAndroidAppStatus,
  useInsideAndroidApp,
} from '@/workbench/android-app';

const APP = 'Atelier for Android';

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
      label={APP}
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

function AppRows({ server }: { server?: string }) {
  const status = useAndroidAppStatus();
  const included = useAndroidAppFile();
  const outdated = included && status !== null && status.version < ANDROID_APP_VERSION;
  return <>
    <SettingRow label="Current server" description={server}>
      <Button size="sm" variant="outline" onClick={switchServer}>
        <ArrowLeftRight aria-hidden="true" /> Switch server
      </Button>
    </SettingRow>
    <SettingRow label={APP} description={outdated ? 'A new version is available' : status && `Version ${status.version}`}>
      {outdated && (
        <Button size="sm" variant="primary" asChild>
          <a href={ANDROID_APP_FILE}><Download aria-hidden="true" /> Update</a>
        </Button>
      )}
    </SettingRow>
  </>;
}
