'use client';

import { applyFontSize, clampFontSize, DEFAULT_FONT_SIZE, FONT_SIZE_STORAGE_KEY } from '@/lib/font-size';
import { NOT_PHONE_SCREEN } from '@/lib/screen-width';
import { applyTheme, getSavedTheme, THEMES } from '@/lib/themes';
import { remember, remembered } from '@/workbench/message-filter';
import {
  disableDeviceNotifications, enableDeviceNotifications, readNotificationPreferences,
  resendDevicePreferences, saveNotificationPreferences,
} from '@/workbench/notification-preferences';
import { openFilesFrom, openFilesKey } from '@/workbench/open-files';

export const LEFT_RAIL = 'workbench.left-rail';
export const RIGHT_RAIL = 'workbench.right-rail';
export const DEVICE_PREFERENCES = 'atelier-device-preferences';

export function fontSize() {
  return clampFontSize(Number(localStorage.getItem(FONT_SIZE_STORAGE_KEY) || DEFAULT_FONT_SIZE));
}

export function railOpen(side: typeof LEFT_RAIL | typeof RIGHT_RAIL) {
  const saved = localStorage.getItem(side);
  return saved === null ? side === LEFT_RAIL || window.matchMedia(NOT_PHONE_SCREEN).matches : saved !== '0';
}

export function openFiles(project: string | null) {
  return project ? openFilesFrom(localStorage.getItem(openFilesKey(project))).map(file => file.path) : [];
}

export function devicePreferences(project: string | null) {
  const notifications = readNotificationPreferences();
  return {
    'appearance.theme': getSavedTheme(),
    'appearance.fontSize': fontSize(),
    'notifications.types': notifications.off,
    'notifications.push': notifications.device,
    'chat.filters': [...remembered()],
    'chat.layout': { left: railOpen(LEFT_RAIL), right: railOpen(RIGHT_RAIL) },
    'editor.openFiles': openFiles(project),
  };
}

function strings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(item => typeof item === 'string');
}

export async function changePreference(key: string, value: unknown, project: string | null) {
  switch (key) {
    case 'appearance.theme': {
      const id = value === 'dark' ? 'default' : value === 'light' ? 'soft-light' : value;
      if (typeof id !== 'string' || !THEMES.some(theme => theme.id === id)) return false;
      applyTheme(id);
      break;
    }
    case 'appearance.fontSize':
      if (typeof value !== 'number' || clampFontSize(value) !== value) return false;
      localStorage.setItem(FONT_SIZE_STORAGE_KEY, String(value));
      applyFontSize(value);
      break;
    case 'notifications.types': {
      if (!strings(value)) return false;
      const next = { ...readNotificationPreferences(), off: value };
      saveNotificationPreferences(next);
      await resendDevicePreferences(next);
      break;
    }
    case 'notifications.push': {
      if (typeof value !== 'boolean') return false;
      const next = { ...readNotificationPreferences(), device: value };
      if (value) {
        if (typeof Notification === 'undefined' || Notification.permission !== 'granted') return false;
        if ((await enableDeviceNotifications(next)).permission !== 'granted') return false;
      } else await disableDeviceNotifications();
      saveNotificationPreferences(next);
      break;
    }
    case 'chat.filters':
      if (!strings(value)) return false;
      remember(new Set(value));
      break;
    case 'chat.layout': {
      if (!value || typeof value !== 'object') return false;
      const { left, right } = value as { left?: unknown; right?: unknown };
      if (typeof left !== 'boolean' && typeof right !== 'boolean') return false;
      if (typeof left === 'boolean') localStorage.setItem(LEFT_RAIL, left ? '1' : '0');
      if (typeof right === 'boolean') localStorage.setItem(RIGHT_RAIL, right ? '1' : '0');
      break;
    }
    case 'editor.openFiles':
      if (!project || !strings(value)) return false;
      localStorage.setItem(openFilesKey(project), JSON.stringify(value.map(path => ({ path, preview: false }))));
      break;
    default:
      return false;
  }
  window.dispatchEvent(new CustomEvent(DEVICE_PREFERENCES, { detail: key }));
  return true;
}
