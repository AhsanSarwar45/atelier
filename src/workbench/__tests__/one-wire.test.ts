/**
 * However much of the app is on screen, the window holds one connection.
 *
 * A browser allows six connections to one address across every window it has,
 * and an event stream never gives its slot back. The app used to open one per
 * feed, so two or three windows spent the whole budget and every ordinary read
 * queued behind streams that would never end — a screen stuck on loading until
 * it was reloaded (bw-zkh4). These are what stop that coming back: the count
 * itself, and the source rule that keeps the next connection from being opened
 * somewhere else.
 *
 * The connection is a socket, which a browser does not count against those six
 * at all — so windows no longer compete for the reads (bw-zkh4.10). That is
 * why nothing here may open an event stream either.
 */
import { readFileSync, readdirSync } from 'fs';
import { join, relative } from 'path';

import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';

/** One connection, as the browser would make it. */
class Stream {
  static open: Stream[] = [];
  static made = 0;

  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;

  constructor(readonly url: string) {
    Stream.made += 1;
    Stream.open.push(this);
  }

  close(): void {
    Stream.open = Stream.open.filter((s) => s !== this);
    this.onclose?.();
  }

  /** The server says something on this connection, on the feed named. */
  says(tag: string, data: string, scope?: string): void {
    this.onmessage?.(tagged(tag, data, scope));
  }

  /** The connection goes away under the window, rather than being hung up. */
  breaks(): void {
    Stream.open = Stream.open.filter((s) => s !== this);
    this.onerror?.();
    this.onclose?.();
  }

  static forget(): void {
    Stream.open = [];
    Stream.made = 0;
  }
}

vi.stubGlobal('WebSocket', Stream);

// eslint-disable-next-line import/first
import {
  forgetEverything,
  onChat,
  onFolder,
  onUpdate,
  onWorkbench,
  streamsOpen,
  watching,
} from '../live-wire';
// eslint-disable-next-line import/first
import { tagged } from './tagged';

/** Lets the wire finish reshaping, which it does once per paint rather than
 * once per hook. */
async function settled(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

const SRC = join(__dirname, '..', '..');
/**
 * The files allowed to open a connection.
 *
 * The rule this list is the exception to is about the app's own news — the
 * board, the server, the open chat — and about event streams, which are what
 * spent the budget of six. Everything that reads news reads it off the one
 * wire, and nothing else may open a second.
 *
 * A shell is the one thing that cannot be carried on it. Its socket belongs to
 * one shell rather than to the window, it comes and goes with the pane drawing
 * it rather than with what is on screen, and what it carries is raw bytes both
 * ways rather than tagged text — so multiplexing it onto the wire would mean
 * the wire carrying frames it must not decode, for a lifetime that is not its
 * own. It costs the reads nothing to open it separately, for the reason the
 * file comment above gives: a browser does not count sockets against the six.
 *
 * That is the whole of the exception. A second EventSource is still forbidden
 * everywhere, and so is a socket opened for anything the wire already carries.
 */
const MAY_OPEN_ONE = ['workbench/live-wire.ts', 'workbench/terminal-pane.tsx'];

function sourceFiles(dir: string, found: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const here = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === '__tests__' || entry.name === 'node_modules') continue;
      sourceFiles(here, found);
    } else if (/\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name)) {
      found.push(here);
    }
  }
  return found;
}

describe('one wire', () => {
  beforeEach(() => {
    forgetEverything();
    Stream.forget();
  });

  afterEach(() => {
    forgetEverything();
    vi.useRealTimers();
  });

  it('is the only place in the app that opens a connection', () => {
    const opening: string[] = [];
    for (const file of sourceFiles(SRC)) {
      const where = relative(SRC, file).split('\\').join('/');
      if (MAY_OPEN_ONE.includes(where)) continue;
      readFileSync(file, 'utf8')
        .split('\n')
        .forEach((line, i) => {
          if (/new\s+(EventSource|WebSocket)\s*\(/.test(line)) opening.push(`${where}:${i + 1}`);
        });
    }
    expect(opening).toEqual([]);
  });

  it('opens exactly one stream however many feeds are read', async () => {
    onFolder('/work/atelier', () => {});
    onWorkbench({ frame: () => {}, dropped: () => {} });
    onChat('abc', { snapshot: () => {}, event: () => {}, since: () => 0 });
    await settled();

    // One open connection, however many feeds there are: the browser limits
    // how many connections can be open at once.
    expect(Stream.open).toHaveLength(1);
    expect(streamsOpen()).toBe(1);

    const asked = Stream.open[0].url;
    expect(asked).toContain('fs=');
    expect(asked).toContain('workbench=1');
    expect(asked).toContain('chat=abc');
  });

  it('asks for nothing at all until something is watched', async () => {
    await settled();
    expect(streamsOpen()).toBe(0);
  });

  it('hands each feed to whoever asked for it, by tag', async () => {
    const serverFeedSaw: string[] = [];
    const chatSaw: string[] = [];
    const drawnFromScratch: string[] = [];
    const chatErrors: string[] = [];

    onWorkbench({ frame: (d) => serverFeedSaw.push(d), dropped: () => {} });
    onChat('abc', {
      snapshot: (d) => drawnFromScratch.push(d),
      event: (d) => chatSaw.push(d),
      error: (d) => chatErrors.push(d),
      since: () => 0,
    });
    await settled();

    const wire = Stream.open[0];
    wire.says('workbench', '{"kind":"snapshot"}');
    wire.says('chat', '{"type":"text"}', 'abc');
    wire.says('chat.snapshot', '{"lastSeq":3}', 'abc');
    wire.says('chat.error', '{"error":"database busy"}', 'abc');

    expect(serverFeedSaw).toEqual(['{"kind":"snapshot"}']);
    expect(chatSaw).toEqual(['{"type":"text"}']);
    expect(drawnFromScratch).toEqual(['{"lastSeq":3}']);
    expect(chatErrors).toEqual(['{"error":"database busy"}']);
  });

  it('drops the previous chat’s last frame while the wire switches chats', async () => {
    const firstSaw: string[] = [];
    const secondSaw: string[] = [];
    const leaveFirst = onChat('first', {
      snapshot: () => {},
      event: (data) => firstSaw.push(data),
      since: () => 0,
    });
    await settled();
    const firstWire = Stream.open[0]!;

    // React removes one chat listener and adds the next in the same paint. The
    // reconnect is queued until that paint ends, so this is the exact interval
    // in which a final frame from `first` used to be handed to `second`.
    leaveFirst();
    onChat('second', {
      snapshot: () => {},
      event: (data) => secondSaw.push(data),
      since: () => 0,
    });
    firstWire.says('chat', 'belongs only to first', 'first');

    expect(firstSaw).toEqual([]);
    expect(secondSaw).toEqual([]);
    await settled();
    Stream.open[0]!.says('chat', 'belongs only to second', 'second');
    expect(secondSaw).toEqual(['belongs only to second']);
  });

  it('never hands a frame with another chat’s identity to the open chat', async () => {
    const saw: string[] = [];
    const snapshots: string[] = [];
    onChat('selected', {
      snapshot: (data) => snapshots.push(data),
      event: (data) => saw.push(data),
      since: () => 0,
    });
    await settled();

    Stream.open[0]!.says('chat', 'foreign sequence', 'some-other-chat');
    Stream.open[0]!.says('chat.snapshot', 'foreign snapshot', 'some-other-chat');
    Stream.open[0]!.says('chat', 'selected sequence', 'selected');
    Stream.open[0]!.says('chat.snapshot', 'selected snapshot', 'selected');

    expect(saw).toEqual(['selected sequence']);
    expect(snapshots).toEqual(['selected snapshot']);
  });

  it('drops an unowned chat frame instead of guessing from the active chat', async () => {
    const saw: string[] = [];
    onChat('selected', { snapshot: () => {}, event: (data) => saw.push(data), since: () => 0 });
    await settled();

    Stream.open[0]!.says('chat', 'has no owner');

    expect(saw).toEqual([]);
  });

  it('never leaves two open while what is watched changes', async () => {
    const letGo = onWorkbench({ frame: () => {}, dropped: () => {} });
    await settled();
    expect(Stream.open).toHaveLength(1);

    onChat('abc', { snapshot: () => {}, event: () => {}, since: () => 0 });
    await settled();
    expect(Stream.open).toHaveLength(1);
    expect(Stream.made).toBe(2);

    letGo();
    await settled();
    expect(Stream.open).toHaveLength(1);
    // The change feed rides on every connection (live-wire.ts, `shape`).
    expect(watching()).toBe('chat=abc&since=0&changes=1');
  });

  it('carries the number of the last thing the chat drew when it asks again', async () => {
    let drawn = 0;
    onChat('abc', { snapshot: () => {}, event: () => {}, since: () => drawn });
    await settled();
    expect(watching()).toContain('since=0');

    // The chat has drawn seven events; something else on screen then changes
    // what the window watches, so the connection is asked again.
    drawn = 7;
    onWorkbench({ frame: () => {}, dropped: () => {} });
    await settled();
    expect(watching()).toContain('since=7');
  });

  it('gives a screen opened during an update the state it is at, on the same connection', async () => {
    onUpdate(() => {});
    await settled();
    Stream.open[0].says('update', '{"phase":"idle"}');
    Stream.open[0].says('update', '{"phase":"downloading"}');

    const heard: string[] = [];
    onUpdate((said) => heard.push(said));
    await settled();

    expect(heard).toEqual(['{"phase":"downloading"}']);
    expect(Stream.made).toBe(1);
  });

  it('does not repeat an update state from a connection that is gone', async () => {
    const leave = onUpdate(() => {});
    await settled();
    Stream.open[0].says('update', '{"phase":"downloading"}');
    leave();
    onWorkbench({ frame: () => {}, dropped: () => {} });
    await settled();

    const heard: string[] = [];
    onUpdate((said) => heard.push(said));

    expect(heard).toEqual([]);
  });

  it('closes the connection when nothing on screen is watching', async () => {
    const letGo = onWorkbench({ frame: () => {}, dropped: () => {} });
    await settled();
    expect(streamsOpen()).toBe(1);

    letGo();
    await settled();
    expect(streamsOpen()).toBe(0);
    expect(Stream.open).toHaveLength(0);
  });

  it('tells its readers when the connection drops, and opens it again', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    let drops = 0;
    onWorkbench({ frame: () => {}, dropped: () => (drops += 1) });
    await settled();

    Stream.open[0].breaks();
    expect(drops).toBe(1);
    expect(streamsOpen()).toBe(0);

    vi.advanceTimersByTime(2_000);
    expect(streamsOpen()).toBe(1);
    expect(Stream.made).toBe(2);
  });

  it('asks the connection it opens again for every watch that was live on the one that died', async () => {
    // A reconnected socket without its subscriptions is as broken for the user
    // as one that never reconnected, and harder to notice: the socket is up,
    // the Files tab looks normal, and nothing watches the folder. This already
    // worked when the test was written (the retry reads the current watches
    // when it fires); the test guards it because the two cases below depend on
    // it (bw-d35r.1).
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    onFolder('/work/atelier', () => {});
    onWorkbench({ frame: () => {}, dropped: () => {} });
    await settled();
    expect(decodeURIComponent(Stream.open[0].url)).toContain('fs=/work/atelier');

    Stream.open[0].breaks();
    expect(streamsOpen()).toBe(0);

    vi.advanceTimersByTime(2_000);
    expect(streamsOpen(), 'the connection never came back').toBe(1);
    const back = decodeURIComponent(Stream.open[0].url);
    expect(back, 'the folder watch was left off the new connection').toContain('fs=/work/atelier');
    expect(back, 'the server feed was left off the new connection').toContain('workbench=1');
  });

  it('carries a watch opened while it is coming back, rather than making it wait out the backing-off', async () => {
    // The drop and a screen mounting can land in the same turn — which is the
    // ordinary case, because a dead connection is what makes a reader move
    // around the app. The wait to the next attempt and the connection itself
    // used to be able to run at the same time: the reshape queued before the
    // drop opened a socket, and the wait went on counting over it. `reshape`
    // hands the shape to a wait that is running rather than re-asking, so
    // every watch opened after that was left off the live connection until the
    // wait ran out — and the wait doubles each time it runs out for nothing,
    // up to thirty seconds (bw-d35r.1).
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    onWorkbench({ frame: () => {}, dropped: () => {} });
    await settled();

    // The Files tab opens, and the connection dies before that reshape lands.
    onFolder('/work/atelier', () => {});
    Stream.open[0].breaks();
    await settled();

    expect(streamsOpen(), 'the connection did not come back at all').toBe(1);
    expect(
      decodeURIComponent(watching()),
      'the folder was left off the connection that was already up',
    ).toContain('fs=/work/atelier');

    // A second tab opens a moment later, with no wait left running to swallow
    // it: it is on the connection at once rather than in some seconds' time.
    onFolder('/work/other', () => {});
    await settled();
    expect(decodeURIComponent(watching())).toContain('fs=/work/other');
  });
});
