/** What selecting a notification does, in the worker file that the browser loads. */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createContext, runInContext } from 'node:vm';

import { describe, expect, it } from 'vitest';

const ADDRESS = 'http://127.0.0.1:4000';

/** Selects a notification that leads to `href` while windows with these addresses are open. */
async function select(href: string, ...open: string[]) {
  const did: string[] = [];
  const windows = open.map((path) => ({
    url: ADDRESS + path,
    focus: () => { did.push(`focus ${path}`); return Promise.resolve(); },
    navigate: (to: string) => { did.push(`${path} → ${to}`); return Promise.resolve(); },
  }));
  const handlers: Record<string, (event: object) => void> = {};
  const clients = { matchAll: () => Promise.resolve(windows), openWindow: (to: string) => { did.push(`open ${to}`); return Promise.resolve(); }, claim: () => Promise.resolve() };
  const self = { addEventListener: (name: string, act: (event: object) => void) => { handlers[name] = act; }, clients, registration: {}, skipWaiting: () => undefined, location: { origin: ADDRESS } };
  runInContext(readFileSync(join(process.cwd(), 'public/notification-worker.js'), 'utf8'), createContext({ self, clients, URL, Promise }));
  let work: Promise<unknown> = Promise.resolve();
  handlers.notificationclick({ notification: { close: () => did.push('close'), data: { href } }, waitUntil: (one: Promise<unknown>) => { work = one; } });
  await work;
  return did;
}

describe('selecting a notification', () => {
  /// given: a window with a project, or none
  /// when: a notification of a chat is selected
  /// then: the window shows the chat; without a window a new one opens
  it('uses an open window as before', async () => {
    expect(await select('/project?id=1', '/')).toEqual(['close', 'focus /', '/ → /project?id=1']);
    expect(await select('/project?id=1')).toEqual(['close', 'open /project?id=1']);
  });

  /// given: a window with a video page, alone or beside a window with a project
  /// when: a notification of a chat is selected
  /// then: the video page is never replaced: the other window is used, or a new one opens
  it('never replaces a video page', async () => {
    expect(await select('/project?id=1', '/sift/video?id=yt:one', '/')).toEqual(['close', 'focus /', '/ → /project?id=1']);
    expect(await select('/project?id=1', '/sift/video?id=yt:one')).toEqual(['close', 'open /project?id=1']);
  });

  /// given: a window with the video that the notification is about
  /// when: that notification is selected
  /// then: the window gets the focus and the video is not loaded again
  it('shows a video that is already open', async () => {
    expect(await select('/sift/video?id=yt:one', '/', '/sift/video?id=yt:one')).toEqual(['close', 'focus /sift/video?id=yt:one']);
  });
});
