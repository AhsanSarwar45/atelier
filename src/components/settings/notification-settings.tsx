'use client';

import { useEffect, useState } from 'react';

import { BatteryCharging, Bell, Download, ExternalLink, Send, Smartphone } from 'lucide-react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
  ANDROID_APP_FILE,
  ANDROID_APP_VERSION,
  type AndroidAppStatus,
  tellAndroidApp,
  useAndroidAppFile,
  useAndroidAppStatus,
  useInsideAndroidApp,
  useTestNotification,
} from '@/workbench/android-app';
import { thisDeviceIsSubscribed } from '@/workbench/device-push';
import {
  disableDeviceNotifications,
  enableDeviceNotifications,
  resendDevicePreferences,
  useNotificationPreferences,
} from '@/workbench/notification-preferences';

const ON = 'On, even when Atelier is closed';

export function NotificationSettings() {
  const { preferences, save } = useNotificationPreferences();
  const insideApp = useInsideAndroidApp();

  const choose = (key: 'needsAction' | 'updates', checked: boolean) => {
    const next = { ...preferences, [key]: checked };
    save(next);
    // The server pushes by what it was last told, so the checkboxes have to
    // reach it too, not only this browser's storage.
    void resendDevicePreferences(next);
  };

  return <>
    <SettingsGroup>
      <SettingRow label="Needs action" description="Permission requests and errors" htmlFor="notify-action">
        <Checkbox id="notify-action" checked={preferences.needsAction} onCheckedChange={(v) => choose('needsAction', v === true)} />
      </SettingRow>
      <SettingRow label="Other updates" description="Chats that finished" htmlFor="notify-updates">
        <Checkbox id="notify-updates" checked={preferences.updates} onCheckedChange={(v) => choose('updates', v === true)} />
      </SettingRow>
    </SettingsGroup>
    <SettingsGroup title="This device">
      {insideApp ? <AppRows /> : <BrowserRows />}
      <TestRow />
    </SettingsGroup>
  </>;
}

/** What a browser can do, and the Android app when this server has it. */
function BrowserRows() {
  const { preferences, save } = useNotificationPreferences();
  // The screens are built ahead of time, so the first render happens with no
  // browser at all and every one of these questions answers "no". Asking again
  // once mounted is what stops the button being drawn permanently disabled on
  // a browser that supports notifications perfectly well (bw-ndlu.3).
  const [permission, setPermission] = useState<NotificationPermission | 'unsupported'>('unsupported');
  // Whether this device is signed up to be pushed to, which is the difference
  // between a notification arriving with the app closed and one arriving only
  // while a window is open (bw-ndlu.3).
  const [pushing, setPushing] = useState(false);
  const [busy, setBusy] = useState(false);
  const appOffered = useAndroidAppFile();
  const [address, setAddress] = useState('');
  useEffect(() => {
    setPermission('Notification' in window ? Notification.permission : 'unsupported');
    setAddress(window.location.origin);
    void thisDeviceIsSubscribed().then(setPushing, () => undefined);
  }, []);

  const device = async () => {
    setBusy(true);
    try {
      if (preferences.device) {
        await disableDeviceNotifications();
        setPushing(false);
        save({ ...preferences, device: false });
        return;
      }
      const { permission: next, pushing: subscribed } = await enableDeviceNotifications(preferences);
      setPermission(next);
      setPushing(subscribed);
      save({ ...preferences, device: next === 'granted' });
    } finally {
      setBusy(false);
    }
  };

  const deviceDescription = permission === 'unsupported'
    ? 'Not supported by this browser'
    : permission === 'denied'
      ? 'Blocked in this browser’s site settings'
      : preferences.device
        ? pushing
          ? ON
          : 'On while an Atelier window is open'
        : 'Show outside the Atelier window';

  return <>
    <SettingRow label="Device notifications" description={deviceDescription}>
      <Button
        size="sm"
        data-testid="enable-device-notifications"
        variant={preferences.device ? 'outline' : 'primary'}
        disabled={busy || permission === 'unsupported' || permission === 'denied'}
        onClick={() => void device()}
      >{preferences.device ? 'Enabled' : 'Enable'}</Button>
    </SettingRow>
    {appOffered && (
      <SettingRow label="Android app" description="Notifications on your local network" data-testid="android-app">
        <Button size="sm" variant="outline" asChild>
          <a href={ANDROID_APP_FILE} download><Download aria-hidden="true" /> Download</a>
        </Button>
        <Button size="sm" variant="outline" asChild>
          <a href={`atelier://connect?url=${encodeURIComponent(address)}`}><Smartphone aria-hidden="true" /> Open in app</a>
        </Button>
      </SettingRow>
    )}
  </>;
}

const APP_STATE: Record<AndroidAppStatus['notifications'], string> = {
  on: ON,
  off: 'Off',
  blocked: 'Blocked in Android settings',
};

/** Inside the Android app, where Android decides what is allowed. */
function AppRows() {
  const status = useAndroidAppStatus();
  const appOffered = useAndroidAppFile();
  if (!status) return <SettingRow label="Device notifications" />;
  const restricted = status.notifications === 'on' && !status.background;
  return <>
    <SettingRow
      label="Device notifications"
      description={restricted ? 'Android may stop them while Atelier is closed' : APP_STATE[status.notifications]}
    >
      {status.notifications === 'off' && (
        <Button size="sm" variant="primary" onClick={() => tellAndroidApp({ type: 'enable-notifications' })}>
          <Bell aria-hidden="true" /> Enable
        </Button>
      )}
      {status.notifications === 'blocked' && (
        <Button size="sm" variant="outline" onClick={() => tellAndroidApp({ type: 'notification-settings' })}>
          <ExternalLink aria-hidden="true" /> Open Android settings
        </Button>
      )}
      {restricted && (
        <Button size="sm" variant="primary" onClick={() => tellAndroidApp({ type: 'allow-background' })}>
          <BatteryCharging aria-hidden="true" /> Allow background use
        </Button>
      )}
    </SettingRow>
    {appOffered && status.version < ANDROID_APP_VERSION && (
      <SettingRow label="Android app" description="A new version is available">
        <Button size="sm" variant="outline" asChild>
          <a href={ANDROID_APP_FILE}><Download aria-hidden="true" /> Update</a>
        </Button>
      </SettingRow>
    )}
  </>;
}

function TestRow() {
  const { busy, text, send } = useTestNotification();
  return (
    <SettingRow label="Test notification" description={<span role="status">{text ?? 'Sent to every connected device'}</span>}>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => void send()}>
        <Send aria-hidden="true" /> Send test notification
      </Button>
    </SettingRow>
  );
}
