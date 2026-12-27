/**
 * A window left open while Atelier is updated reloads itself.
 *
 * 0.26.11 replaced the `tasks.changed` message with a change feed. A window
 * still running the 0.26.10 front end heard neither, so a task proposal never
 * reached its waiting bar. Only a window that was connected at the moment the
 * update finished reloaded; one that was asleep or offline came back to the new
 * server with the old front end and kept it. The server now names its version
 * at the start of every connection, and a window that hears a different one
 * from the first it heard reloads.
 */
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { tagged } from './tagged';

class Stream {
  static open: Stream[] = [];
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(readonly url: string) { Stream.open.push(this); }
  close(): void { Stream.open = Stream.open.filter((s) => s !== this); }
  names(version: unknown): void { this.onmessage?.(tagged('server', JSON.stringify(version))); }
  breaks(): void { this.close(); this.onclose?.(); }
}

const reload = vi.fn();
let stop: () => void = () => {};

beforeEach(async () => {
  vi.useFakeTimers();
  vi.stubGlobal('WebSocket', Stream);
  vi.stubGlobal('location', { ...window.location, href: 'http://localhost/project', reload });
  Stream.open = [];
  reload.mockReset();
  const { forgetEverything, onWorkbench } = await import('../live-wire');
  forgetEverything();
  stop = onWorkbench({ frame: () => {}, dropped: () => {} });
});
afterEach(() => { stop(); vi.unstubAllGlobals(); vi.useRealTimers(); });

/** The connection drops, and the window opens another. */
async function comesBack(): Promise<Stream> {
  Stream.open[0].breaks();
  await vi.advanceTimersByTimeAsync(31_000);
  expect(Stream.open).toHaveLength(1);
  return Stream.open[0];
}

it('reloads when it comes back to a server of another version', async () => {
  Stream.open[0].names({ version: '0.26.10' });
  expect(reload).not.toHaveBeenCalled();
  (await comesBack()).names({ version: '0.26.11' });
  expect(reload, 'the window kept the old front end after an update').toHaveBeenCalledTimes(1);
});

it('stays as it is when it comes back to the same version', async () => {
  Stream.open[0].names({ version: '0.26.11' });
  const back = await comesBack();
  back.names({ version: '0.26.11' });
  back.names({});
  expect(reload).not.toHaveBeenCalled();
});

it('waits with the reload while a page holds it, and says that one is due', async () => {
  const { holdReload, isOutdated, onOutdated } = await import('../live-wire');
  const heard = vi.fn();
  onOutdated(heard);
  const first = holdReload();
  const second = holdReload();
  Stream.open[0].names({ version: '0.26.11' });
  expect(isOutdated()).toBe(false);
  (await comesBack()).names({ version: '0.26.12' });
  expect(reload, 'the page was reloaded under what it plays').not.toHaveBeenCalled();
  expect(heard).toHaveBeenCalledTimes(1);
  expect(isOutdated()).toBe(true);
  first();
  first();
  expect(reload).not.toHaveBeenCalled();
  second();
  expect(reload, 'the reload that was due never came').toHaveBeenCalledTimes(1);
});
