/**
 * A window's copy of server data always ends up equal to the server's.
 *
 * Whatever happens on the way — changes landing while the connection is
 * down, a connection too slow to be told at once, reads that fail — once the
 * network settles the copy holds what the server holds. Each seed runs a
 * different random sequence of those against a faithful fake server: it
 * numbers its changes, remembers where each connection asked to start from,
 * and answers a read with what it holds now.
 */
import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { tagged } from './tagged';

/** A small seeded random source, so a failing seed can be run again. */
function random(seed: number): () => number {
  let state = seed >>> 0 || 1;
  return () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) / 4_294_967_296;
  };
}

interface Change { kind: string; key: string }

class FakeServer {
  value = 0;
  rev = 10;
  log: Array<{ rev: number; change: Change }> = [];
  failing = false;
  sockets: FakeSocket[] = [];

  write(change: Change): void {
    this.rev += 1;
    if (change.kind === 'tasks' && change.key === 'p1') this.value += 1;
    this.log.push({ rev: this.rev, change });
  }

  read = async (): Promise<number> => {
    if (this.failing) throw new Error('the server is busy');
    return this.value;
  };

  current(): FakeSocket | undefined {
    const last = this.sockets[this.sockets.length - 1];
    return last && !last.closed ? last : undefined;
  }
}

let server = new FakeServer();

class FakeSocket {
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: (() => void) | null = null;
  closed = false;
  /** How far this connection has told the window. */
  told: number | null;
  constructor(readonly url: string) {
    const from = new URL(url).searchParams.get('changes_from');
    this.told = from === null ? null : Number(from);
    server.sockets.push(this);
  }
  close(): void {
    this.closed = true;
  }
  /** Tell the window everything since where this connection stands. */
  catchUp(): void {
    if (this.closed || !this.url.includes('changes=')) return;
    if (this.told === null || this.told > server.rev) {
      this.told = server.rev;
      this.onmessage?.(tagged('changes', JSON.stringify({ rev: server.rev, reset: true })));
      return;
    }
    const from = this.told;
    const changed = server.log.filter((entry) => entry.rev > from).map((entry) => entry.change);
    if (changed.length === 0) return;
    this.told = server.rev;
    this.onmessage?.(tagged('changes', JSON.stringify({ rev: server.rev, changed })));
  }
  drop(): void {
    this.closed = true;
    this.onclose?.();
  }
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function oneRun(seed: number): Promise<{ copy: number; server: number }> {
  server = new FakeServer();
  vi.resetModules();
  vi.stubGlobal('WebSocket', FakeSocket);
  const { syncedStore } = await import('@/workbench/synced');
  const { forgetEverything } = await import('@/workbench/live-wire');
  const store = syncedStore<number>({
    matches: (change) => change.kind === 'tasks' && change.key === 'p1',
    read: server.read,
    initial: -1,
  });
  const stop = store.subscribe(() => {});
  const next = random(seed);
  await vi.advanceTimersByTimeAsync(10);
  server.current()?.catchUp();

  for (let step = 0; step < 40; step += 1) {
    const roll = next();
    if (roll < 0.35) server.write({ kind: 'tasks', key: next() < 0.8 ? 'p1' : 'p2' });
    else if (roll < 0.55) server.current()?.catchUp();
    else if (roll < 0.65) server.current()?.drop();
    else if (roll < 0.8) server.failing = !server.failing;
    await vi.advanceTimersByTimeAsync(Math.floor(next() * 3_000));
  }

  // The network settles: the server answers, and the open connection speaks.
  server.failing = false;
  for (let settle = 0; settle < 6; settle += 1) {
    await vi.advanceTimersByTimeAsync(20_000);
    server.current()?.catchUp();
  }
  await vi.advanceTimersByTimeAsync(40_000);
  const copy = store.get();
  stop();
  forgetEverything();
  return { copy, server: server.value };
}

describe('a synced copy of server data', () => {
  it('ends up equal to the server after drops, slow delivery and failed reads', async () => {
    vi.useFakeTimers();
    const wrong: string[] = [];
    for (let seed = 1; seed <= 40; seed += 1) {
      const { copy, server: held } = await oneRun(seed);
      if (copy !== held) wrong.push(`seed ${seed}: copy ${copy}, server ${held}`);
    }
    expect(wrong, 'the copy never caught up with the server').toEqual([]);
  }, 60_000);

  it('is drawn at once by a screen that is opened again, and read again behind it', async () => {
    server = new FakeServer();
    vi.resetModules();
    vi.stubGlobal('WebSocket', FakeSocket);
    const { useSynced } = await import('@/workbench/synced');
    const { forgetEverything } = await import('@/workbench/live-wire');
    const open = (key: string, keep: boolean) =>
      renderHook(() => useSynced(key, (change) => change.kind === 'tasks', server.read, -1, { keep }));
    const settle = () => act(async () => { await new Promise((done) => setTimeout(done, 5)); });

    for (const keep of [true, false]) {
      server.value = 1;
      const first = open(`a copy ${keep}`, keep);
      expect(first.result.current.data).toBe(-1);
      await settle();
      expect(first.result.current.data).toBe(1);
      first.unmount();
      server.value = 2;
      const second = open(`a copy ${keep}`, keep);
      expect(second.result.current.data).toBe(keep ? 1 : -1);
      await settle();
      expect(second.result.current.data).toBe(2);
      second.unmount();
    }
    forgetEverything();
  });
});
