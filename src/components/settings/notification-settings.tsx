'use client';

import { useEffect, useState } from 'react';

import { BatteryCharging, Bell, ExternalLink, Send } from 'lucide-react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { useFieldIds } from '@/hooks/use-field-ids';
import {
  type AndroidAppStatus,
  tellAndroidApp,
  useAndroidAppStatus,
  useInsideAndroidApp,
  useTestNotification,
} from '@/workbench/android-app';
import { thisDeviceIsSubscribed } from '@/workbench/device-push';
import { NEEDS_ACTION, type NotificationKind, UPDATES } from '@/workbench/notification-kinds';
import {
  disableDeviceNotifications,
  enableDeviceNotifications,
  resendDevicePreferences,
  useNotificationPreferences,
} from '@/workbench/notification-preferences';

const ON = 'On, even when Atelier is closed';

export function NotificationSettings() {
  const insideApp = useInsideAndroidApp();
  return <>
    <SettingsGroup title="Needs action">
      <KindRows kinds={NEEDS_ACTION} />
    </SettingsGroup>
    <SettingsGroup title="Updates" icon={<Bell />}>
      <KindRows kinds={UPDATES} />
    </SettingsGroup>
    <SettingsGroup title="This device">
      {insideApp ? <AppRow /> : <BrowserRow />}
      <TestRow />
    </SettingsGroup>
  </>;
}

function KindRows({ kinds }: { kinds: NotificationKind[] }) {
  const fieldId = useFieldIds();
  const { preferences, save } = useNotificationPreferences();

  const choose = (kind: string, checked: boolean) => {
    const others = preferences.off.filter((one) => one !== kind);
    const next = { ...preferences, off: checked ? others : [...others, kind] };
    save(next);
    // The server pushes by what it was last told, so the checkboxes have to
    // reach it too, not only this browser's storage.
    void resendDevicePreferences(next);
  };

  return kinds.map(({ kind, label, description }) => (
    <SettingRow key={kind} label={label} description={description} htmlFor={fieldId(kind)}>
      <Checkbox id={fieldId(kind)} checked={!preferences.off.includes(kind)} onCheckedChange={(checked) => choose(kind, checked === true)} />
    </SettingRow>
  ));
}

function BrowserRow() {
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
  useEffect(() => {
    setPermission('Notification' in window ? Notification.permission : 'unsupported');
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

  return (
    <SettingRow label="Device notifications" description={deviceDescription}>
      <Button
        size="sm"
        data-testid="enable-device-notifications"
        variant={preferences.device ? 'outline' : 'primary'}
        disabled={busy || permission === 'unsupported' || permission === 'denied'}
        onClick={() => void device()}
      >{preferences.device ? 'Enabled' : 'Enable'}</Button>
    </SettingRow>
  );
}

const APP_STATE: Record<AndroidAppStatus['notifications'], string> = {
  on: ON,
  off: 'Off',
  blocked: 'Blocked in Android settings',
};

/** Inside the Android app, where Android decides what is allowed. */
function AppRow() {
  const status = useAndroidAppStatus();
  if (!status) return <SettingRow label="Device notifications" />;
  const restricted = status.notifications === 'on' && !status.background;
  return (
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
  );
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
