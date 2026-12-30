'use client';

import { useCallback, useEffect, useState } from 'react';

import { tellAndroidApp } from '@/workbench/android-app';
import { subscribeThisDevice, unsubscribeThisDevice } from '@/workbench/device-push';
import { NEEDS_ACTION, OFF_BY_DEFAULT, UPDATES, wantedKinds } from '@/workbench/notification-kinds';

export interface NotificationPreferences {
  /** The kinds that are off (`notification-kinds.ts`). */
  off: string[];
  device: boolean;
}
export const DEFAULT_NOTIFICATION_PREFERENCES: NotificationPreferences = { off: OFF_BY_DEFAULT, device: false };
const KEY = 'atelier.notification-preferences.v1';

export function readNotificationPreferences(): NotificationPreferences {
  if (typeof window === 'undefined') return DEFAULT_NOTIFICATION_PREFERENCES;
  try { return asPreferences(JSON.parse(localStorage.getItem(KEY) ?? '{}')); }
  catch { return DEFAULT_NOTIFICATION_PREFERENCES; }
}

/** A saved value, which from before there were kinds is two choices: `needsAction` and `updates`. */
function asPreferences(saved: { off?: unknown; device?: unknown; needsAction?: unknown; updates?: unknown }): NotificationPreferences {
  const device = saved.device === true;
  if (Array.isArray(saved.off)) return { off: saved.off.filter((kind) => typeof kind === 'string'), device };
  const disabled = [...(saved.needsAction === false ? NEEDS_ACTION : []), ...(saved.updates === false ? UPDATES : [])];
  return { off: [...new Set([...OFF_BY_DEFAULT, ...disabled.map(({ kind }) => kind)])], device };
}

export function useNotificationPreferences() {
  const [preferences, setPreferences] = useState(DEFAULT_NOTIFICATION_PREFERENCES);
  useEffect(() => setPreferences(readNotificationPreferences()), []);
  const save = useCallback((next: NotificationPreferences) => {
    localStorage.setItem(KEY, JSON.stringify(next));
    setPreferences(next);
    window.dispatchEvent(new CustomEvent('atelier-notification-preferences', { detail: next }));
  }, []);
  useEffect(() => {
    const changed = (event: Event) => setPreferences((event as CustomEvent<NotificationPreferences>).detail);
    window.addEventListener('atelier-notification-preferences', changed);
    return () => window.removeEventListener('atelier-notification-preferences', changed);
  }, []);
  return { preferences, save };
}

/**
 * What turning device notifications on achieved. `pushing` is the part that
 * matters on a phone: false means notifications still only arrive while a
 * window is open, because the server has no push keys or the browser has no
 * push service (bw-ndlu.3).
 */
export interface DeviceNotificationResult { permission: NotificationPermission; pushing: boolean }

export async function enableDeviceNotifications(preferences: NotificationPreferences): Promise<DeviceNotificationResult> {
  if (!('Notification' in window)) return { permission: 'denied', pushing: false };
  const permission = await Notification.requestPermission();
  if (permission !== 'granted' || !('serviceWorker' in navigator)) return { permission, pushing: false };
  await navigator.serviceWorker.register('/notification-worker.js');
  // A device that cannot be pushed to is still worth having registered: the
  // open page draws through the same worker.
  const pushing = await subscribeThisDevice({ ...preferences, device: true }).catch(() => false);
  return { permission, pushing };
}

/** Stop this device being pushed to, without touching the browser permission. */
export async function disableDeviceNotifications(): Promise<void> {
  await unsubscribeThisDevice().catch(() => undefined);
}

/**
 * Keep the server's copy of what this device wants to hear about in step with
 * the checkboxes. The Android app keeps it itself and asks the server for it.
 * Does nothing in a browser that was never subscribed.
 */
export async function resendDevicePreferences(preferences: NotificationPreferences): Promise<void> {
  if (tellAndroidApp({ type: 'preferences', ...wantedKinds(preferences.off) })) return;
  if (!preferences.device) return;
  await subscribeThisDevice(preferences).catch(() => undefined);
}

export async function showDeviceNotification(title: string, body: string, href: string, tag: string = href) {
  if (!('Notification' in window) || Notification.permission !== 'granted') return;
  if ('serviceWorker' in navigator) {
    const registration = await navigator.serviceWorker.ready;
    await registration.showNotification(title, { body, icon: '/icon-192.png', tag, data: { href } });
  } else new Notification(title, { body, icon: '/icon-192.png', tag });
}
