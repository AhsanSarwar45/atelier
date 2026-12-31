'use client';

import { useEffect } from 'react';


import { appPages, GROUP_PLACE, projectPages, searchSettings, settingsHref } from '@/components/settings/settings-map';
import { useRouter } from '@/hooks/use-router';
import { addressWith, whereFrom } from '@/lib/address';
import { projects, request } from '@/lib/api';
import { changePreference, devicePreferences, openFiles } from '@/workbench/device-preferences';

interface DeviceAction {
  id: string;
  device: string;
  window: string;
  kind: 'chat' | 'message' | 'file' | 'settings' | 'preference';
  target: string;
  value?: unknown;
  projectId?: string;
  root?: string;
  chatId?: string;
}

function identity(store: Storage, key: string): string {
  const saved = store.getItem(key);
  if (saved) return saved;
  // LAN pages can use getRandomValues even when randomUUID is unavailable.
  const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, '0')).join('');
  store.setItem(key, id);
  return id;
}

function element(name: string) {
  return document.querySelector<HTMLElement>('[data-testid="' + CSS.escape(name) + '"]');
}

function projectAddress() {
  return whereFrom(new URLSearchParams(location.search));
}

/** Send control identifiers and states only. A label, tooltip or input value can contain private text. */
function controls() {
  const rows = [];
  for (const node of document.querySelectorAll<HTMLElement>('button[data-testid], [role="button"][data-testid], [role="switch"][data-testid]')) {
    const id = node.dataset.testid;
    if (!id || !/^[a-z][a-z-]{1,63}$/.test(id) || node.closest('[hidden], [aria-hidden="true"]')) continue;
    const enabled = !node.matches(':disabled, [aria-disabled="true"]');
    const reason = !enabled && id === 'file-viewer-save'
      ? element('file-viewer-dirty') ? 'Saving' : 'No changes'
      : undefined;
    rows.push({ id, enabled, reason });
  }
  return rows;
}

function snapshot() {
  const where = projectAddress();
  const preferences = devicePreferences(where.id);
  return {
    active: document.hasFocus(),
    visible: !document.hidden,
    preferences,
    notifications: {
      enabled: preferences['notifications.push'],
      permission: typeof Notification === 'undefined' ? 'unavailable' : Notification.permission,
    },
    screen: {
      page: location.pathname, projectId: where.id,
      chatId: element('chat-tab')?.dataset.sessionId ?? where.chat,
      tab: location.pathname === '/project' ? where.tab : null,
      settings: where.settings ?? new URLSearchParams(location.search).get('section'),
      file: where.file, line: where.line, task: where.task,
      openFiles: preferences['editor.openFiles'], controls: controls(),
    },
  };
}

function settingsAddress(target: string, project: string | null) {
  const key = target.replace(/^setting\./, '');
  const [group, field] = key.split('.');
  const local = target.startsWith('project-section.') || ['project', 'workflows', 'ledger'].includes(group);
  const pages = local ? projectPages() : appPages();
  const section = target.replace(/^(project-)?section\./, '');
  const label = (field || group).replace(/([a-z])([A-Z])/g, '$1 $2');
  const place = pages.some(p => p.id === section) ? { page: section }
    : GROUP_PLACE[group] ?? searchSettings(pages, label)[0] ?? searchSettings(pages, group)[0];
  if (!place || (local && !project)) return null;
  const scope = local ? 'project' : 'app';
  return {
    href: settingsHref(scope, place, project),
    applied: () => {
      const page = new URLSearchParams(location.search).get(local ? 'settings' : 'section');
      return page === place.page && !!element('settings-body');
    },
  };
}

async function waitUntil(check: () => boolean, signal: AbortSignal) {
  const deadline = performance.now() + 10_000;
  while (!signal.aborted && performance.now() < deadline) {
    if (check()) return true;
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  return false;
}

type Navigate = (href: string) => void;

async function apply(action: DeviceAction, navigate: Navigate, signal: AbortSignal): Promise<boolean> {
  const { kind, target } = action;
  const current = projectAddress();
  const project = action.projectId ?? current.id;
  const dirty = !!element('file-viewer-dirty');
  if (kind === 'preference') {
    if (target !== 'editor.openFiles') return changePreference(target, action.value, project);
    if (dirty || !project || !Array.isArray(action.value)) return false;
    const previous = openFiles(project);
    if (!await changePreference(target, action.value, project)) return false;
    const files = openFiles(project);
    const added = [...files].reverse().find(path => !previous.includes(path));
    if (added) return apply({ ...action, kind: 'file', target: added }, navigate, signal);
    if (current.id === project && current.file && !files.includes(current.file)) {
      const next = files.at(-1) ?? null;
      navigate(addressWith(new URLSearchParams(), { id: project, tab: 'files', file: next }));
      return waitUntil(() => projectAddress().file === next, signal);
    }
    return true;
  }
  if (dirty || !target) return false;
  if (kind === 'settings') {
    const address = settingsAddress(target, project);
    if (!address) return false;
    navigate(address.href);
    return waitUntil(address.applied, signal);
  }
  if (kind === 'file') {
    if (!project || target.split('/').includes('..')) return false;
    const file = target.startsWith('/') ? target : action.root && action.root + '/' + target;
    if (!file || (action.root && !file.startsWith(action.root + '/'))) return false;
    navigate(addressWith(new URLSearchParams(), { id: project, tab: 'files', file }));
    return waitUntil(() => element('files-viewer')?.dataset.file === file &&
      !!element('file-viewer-header') && !element('file-viewer-loading') && !element('file-viewer-error'), signal);
  }
  if (kind !== 'chat' && kind !== 'message') return false;
  const chat = kind === 'chat' ? target : action.chatId ?? current.chat;
  if (!chat || chat === '.' || chat === '..') return false;
  const response = await request('/api/workbench/session/' + encodeURIComponent(chat), { signal });
  if (!response.ok) return false;
  const { projectPath } = await response.json();
  const projectId = projectPath === action.root ? action.projectId
    : (await projects.list()).find(p => p.path === projectPath)?.id;
  if (!projectId || signal.aborted) return false;
  const message = kind === 'message' ? target : null;
  navigate(addressWith(new URLSearchParams(), { id: projectId, tab: 'chat', chat, message }));
  return waitUntil(() => {
    const tab = element('chat-tab');
    if (tab?.dataset.sessionId !== chat || element('chat-loading')) return false;
    return !message || !!tab.querySelector('[data-transcript-key="message:' + CSS.escape(message) + '"]');
  }, signal);
}

async function post(route: 'sync' | 'ack', body: object, options: RequestInit) {
  return request('/api/devices/' + route, {
    ...options, method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
  });
}

/** One request at a time per window. A lost acknowledgement retries the receipt, not the navigation. */
export function DeviceSync() {
  const router = useRouter();
  useEffect(() => {
    let device: string;
    let windowId: string;
    try {
      device = identity(localStorage, 'atelier.device');
      windowId = identity(sessionStorage, 'atelier.window');
    } catch {
      return;
    }
    const address = { device, window: windowId };
    const cancel = new AbortController();
    const { signal } = cancel;
    const receipts = new Map<string, boolean>();
    let timer: number;
    let running = false;
    let revision = 0;
    const sync = async () => {
      if (signal.aborted || running) return;
      running = true;
      let delay = document.hidden ? 15_000 : 3_000;
      try {
        if (!navigator.onLine) return;
        const response = await post('sync', { ...address, revision: ++revision, online: true, ...snapshot() }, { signal });
        if (!response.ok) throw new Error();
        const { pending }: { pending: DeviceAction[] } = await response.json();
        for (const action of pending) {
          if (signal.aborted || action.window !== windowId || action.device !== device) continue;
          let applied = receipts.get(action.id);
          if (applied === undefined) {
            applied = await apply(action, href => router.push(href), signal).catch(() => false);
            receipts.set(action.id, applied);
          }
          const ack = await post('ack', { ...address, id: action.id, status: applied ? 'applied' : 'failed',
            reason: applied ? undefined : 'The window could not apply the requested change.' }, { signal });
          if (ack.ok || ack.status === 404) receipts.delete(action.id);
          delay = 200;
        }
      } catch {
        delay = 15_000;
      } finally {
        running = false;
        if (!signal.aborted) timer = window.setTimeout(sync, delay);
      }
    };
    const update = () => {
      window.clearTimeout(timer);
      if (!running) timer = window.setTimeout(sync, 100);
    };
    const disconnect = () => {
      window.clearTimeout(timer);
      void post('sync', { ...address, revision: ++revision, ...snapshot(), online: false }, { keepalive: true }).catch(() => {});
    };
    window.addEventListener('pagehide', disconnect);
    window.addEventListener('pageshow', update);
    window.addEventListener('online', update);
    window.addEventListener('focus', update);
    document.addEventListener('visibilitychange', update);
    update();
    return () => {
      cancel.abort();
      window.clearTimeout(timer);
      window.removeEventListener('pagehide', disconnect);
      window.removeEventListener('pageshow', update);
      window.removeEventListener('online', update);
      window.removeEventListener('focus', update);
      document.removeEventListener('visibilitychange', update);
    };
  }, [router]);
  return null;
}
