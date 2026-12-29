import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';

import { readNotificationPreferences, useNotificationPreferences } from '@/workbench/notification-preferences';

describe('notification preferences', () => {
  beforeEach(() => localStorage.clear());

  it('starts with every kind but worker requests on and device delivery off', () => {
    expect(readNotificationPreferences()).toEqual({ off: ['worker'], device: false });
  });

  it('keeps a device choice for the next screen', () => {
    const { result } = renderHook(() => useNotificationPreferences());
    act(() => result.current.save({ off: ['error'], device: true }));
    expect(readNotificationPreferences()).toEqual({ off: ['error'], device: true });
  });

  it('keeps the choices from before there were kinds', () => {
    localStorage.setItem('atelier.notification-preferences.v1', JSON.stringify({ needsAction: false, updates: true, device: true }));
    const { off, device } = readNotificationPreferences();
    expect(off.toSorted()).toEqual(['error', 'merge', 'permission', 'plan', 'proposal', 'question', 'review', 'root-access', 'worker']);
    expect(device).toBe(true);
  });
});
