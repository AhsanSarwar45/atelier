'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

interface ChatPreferences {
  since: number;
  pins: string[];
  seen: Record<string, number>;
}

function load(key: string): ChatPreferences | null {
  try {
    const value = JSON.parse(localStorage.getItem(key) ?? 'null');
    if (typeof value?.since === 'number' && Array.isArray(value.pins) &&
      value.seen && typeof value.seen === 'object') return value;
  } catch { /* This browser may block storage. */ }
  return null;
}

/** ProjectChats remounts for each project. Use the first visit as the
 * baseline so a new browser does not mark the entire history unread. */
export function useChatListPreferences(project: string, active: string | null) {
  const key = 'atelier:chat-list:' + project;
  const [prefs, set] = useState<ChatPreferences>(() => load(key) ?? { since: Date.now(), pins: [], seen: {} });
  const current = useRef(prefs);
  const update = useCallback((change: (prev: ChatPreferences) => ChatPreferences) => {
    const next = change(current.current);
    current.current = next;
    try { localStorage.setItem(key, JSON.stringify(next)); } catch { /* Keep session preferences. */ }
    set(next);
  }, [key]);

  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key !== key) return;
      const next = load(key);
      if (next) {
        current.current = next;
        set(next);
      }
    };
    window.addEventListener('storage', sync);
    return () => window.removeEventListener('storage', sync);
  }, [key]);

  useEffect(() => {
    if (!active) return;
    const seen = () => {
      const now = Date.now();
      update(prev => ({ ...prev, seen: { ...prev.seen, [active]: now } }));
    };
    // Record the last visible instant, including when the tab is closed.
    if (!document.hidden) seen();
    document.addEventListener('visibilitychange', seen);
    return () => {
      document.removeEventListener('visibilitychange', seen);
      if (!document.hidden) seen();
    };
  }, [active, update]);

  const togglePin = useCallback((id: string) => {
    update(prev => ({ ...prev, pins: prev.pins.includes(id) ? prev.pins.filter(pin => pin !== id) : [id, ...prev.pins] }));
  }, [update]);
  return {
    pins: prefs.pins,
    togglePin,
    unread(id: string, last: string) {
      return id !== active && Date.parse(last) > (prefs.seen[id] ?? prefs.since);
    },
  };
}
