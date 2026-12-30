import { randomUUID } from 'node:crypto';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { chromium, expect, test as base, type APIRequestContext, type Page } from '@playwright/test';

import { discardFixture, makeFixtureProject } from './fixture-project';
import {
  raggedChatSaid,
  raggedChatSaidWithImages,
  writeLongChat,
  type LongChat,
  type Spoken,
} from './fixture-record';

const test = process.env.CDP_URL ? base.extend({
  browser: [async ({}, use) => {
    await use(await chromium.connectOverCDP(process.env.CDP_URL!));
  }, { scope: 'worker' }],
}) : base;

/**
 * Scrolling up through a long chat, and what it does to the words being read.
 *
 * The chat draws only the rows in the pane and a band around them, and guesses
 * the height of every row it has not drawn yet. A guess is wrong by however far
 * the row it stands for is from an average one — and the moment the real row is
 * drawn and measured, everything below it moves by the difference. If nobody
 * puts the pane back, the user's own line jumps.
 *
 * Every case here asserts the same invariant: THE ROW THE USER IS LOOKING AT
 * MOVES BY THE WHEEL DELTA AND NOT A PIXEL MORE — while the user is scrolling,
 * and not at all once they have stopped. It is read against the pane
 * rather than the page, because a pane put back by the app moves under a row
 * that does not, and that is the fix working rather than the fault.
 *
 * "Once they have stopped" is counted from the frame the last turn was delivered
 * in, not from the first still frame. Turns arrive 40ms apart and a frame is
 * 16ms, so the gap between two turns is three still frames — and a watch that
 * calls that rest reports the whole rest of the user's own gesture as a jump
 * of a hundred pixels and more, on a chat that is behaving perfectly (bw-cdav.2).
 *
 * The conversation is deliberately ragged: a one-line answer above a forty-line
 * one, the way a real chat reads. Every earlier scrolling case is built on
 * messages that are all one line, where every guess is right and none of this
 * can be seen (bw-cdav).
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/scrolling-up-is-smooth.spec.ts
 */

const HELLO_MS = 120_000;

/** How far the row being read may drift while nobody is scrolling. */
const STILL = 4;

/** How far the user wheels in one go, and how far the row must therefore move. */
const WHEEL = 200;

/** How many messages the chat contains. Several pages of forty. */
const MESSAGES = 200;

const RUN = join(process.env.WORKBENCH_E2E_RUN ?? join(__dirname, '..', '.e2e-run'), 'smooth');

const SHOTS = join(process.cwd(), 'tests', 'results');

interface Ground {
  projectId: string;
  chat: LongChat;
  away: () => Promise<void>;
}

async function makeGround(
  request: APIRequestContext,
  called: string,
  said: (n: number) => Spoken,
): Promise<Ground> {
  const where = join(RUN, called);
  const project = join(where, 'project');
  discardFixture(where);
  mkdirSync(where, { recursive: true });
  makeFixtureProject(project, join(where, 'reporting'));
  // Unmarked on purpose. A project marked `isTest` is left out of
  // `GET /api/projects`, which is the only list the project screen reads — so
  // the screen draws "This project could not be loaded" and a case that navigates
  // to one can do nothing at all (bw-1cqk). It is deleted below, and the run's
  // whole data directory is thrown away before the next one.
  const made = await request.post('/api/projects', {
    data: { name: `workbench-smooth-${called}`, path: project },
  });
  expect(made.status(), await made.text()).toBe(201);
  const listed = (await made.json()) as { id: string };
  const chat = writeLongChat({ cwd: project, sessionId: randomUUID(), count: MESSAGES, said });
  return {
    projectId: listed.id,
    chat,
    away: async () => {
      chat.remove();
      await request.delete(`/api/projects/${listed.id}`);
      discardFixture(where);
    },
  };
}

/** Opens the chat and waits until its end is drawn and standing still. */
async function readChat(page: Page, ground: Ground): Promise<void> {
  await page.goto(`/project?id=${ground.projectId}&tab=chat`);
  if ((page.viewportSize()?.width ?? 0) < 768) {
    await page.getByTestId('chat-rail-toggle').click();
  }
  await expect(page.getByTestId('chat-sidebar')).toBeVisible({ timeout: HELLO_MS });
  const row = page.locator(`[data-testid="restore-row"][data-external-id="${ground.chat.sessionId}"]`);
  await row.waitFor({ timeout: HELLO_MS });
  await row.getByTestId('row-name').click();
  await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });
  await page.getByTestId('virtual-transcript').waitFor({ timeout: HELLO_MS });
  await settled(page);
}

async function place(page: Page): Promise<{ top: number; end: number; loaded: number }> {
  return page.evaluate(() => {
    const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
    const drawn = document.querySelector('[data-testid="virtual-transcript"]') as HTMLElement | null;
    return {
      top: box.scrollTop,
      end: box.scrollHeight - box.clientHeight,
      loaded: Number(drawn?.dataset.loadedItems ?? 0),
    };
  });
}

async function settled(page: Page, still = 400, most = 30_000): Promise<void> {
  const until = Date.now() + most;
  let was = await place(page);
  while (Date.now() < until) {
    await page.waitForTimeout(still);
    const now = await place(page);
    if (now.loaded === was.loaded && Math.abs(now.end - was.end) < 1) return;
    was = now;
  }
}

/** One frame of the watch below: where the pane is, and where the row is in it. */
interface Frame {
  top: number;
  row: number | null;
}

interface Watched {
  /** The row the watch was following, by the chat's own key for it. */
  key: string;
  frames: Frame[];
  /** How far the row moved after the wheel was spent and it had come to rest. */
  drift: number;
  /** The whole of the pane's own travel, so a case can say the wheel worked. */
  travelled: number;
  /** Which frame it came to rest in, or -1 if it never did. */
  rest: number;
  /** How far down the pane the row ended up, from where it started. */
  moved: number | null;
}

/**
 * Starts following the row at the top of the pane, frame by frame.
 *
 * Frame by frame rather than before-and-after: a jump is over in one frame and
 * a pane that lands back where it started leaves nothing to find afterwards.
 */
async function watch(page: Page, visible = false): Promise<void> {
  await page.evaluate((visible) => {
    const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
    const seen = () => box.getBoundingClientRect();
    const rows = [...box.querySelectorAll<HTMLElement>('[data-transcript-key]')];
    const found = visible ? rows.find((r) => {
      const rect = r.getBoundingClientRect();
      return rect.top <= seen().top + 40 && rect.bottom > seen().top + 40;
    }) : rows.find((r) => r.getBoundingClientRect().top > seen().top + 8) ?? rows[0];
    const key = found?.dataset.transcriptKey ?? '';
    const state: {
      key: string;
      frames: { top: number; row: number | null }[];
      raf: number;
      /** The frame the last wheel turn was delivered in; -1 until it is. */
      spent: number;
    } = {
      key,
      frames: [],
      raf: 0,
      spent: -1,
    };
    (window as unknown as { __smooth?: typeof state }).__smooth = state;
    const look = () => {
      const el = box.querySelector<HTMLElement>(`[data-transcript-key="${CSS.escape(key)}"]`);
      state.frames.push({
        top: box.scrollTop,
        row: el ? el.getBoundingClientRect().top - seen().top : null,
      });
      state.raf = requestAnimationFrame(look);
    };
    look();
  }, visible);
}

/** Stops the watch and reads what it saw. */
async function stopWatch(page: Page): Promise<Watched> {
  return page.evaluate(() => {
    const state = (window as unknown as {
      __smooth?: { key: string; frames: Frame[]; raf: number; spent: number };
    }).__smooth;
    if (!state) throw new Error('nothing was being watched');
    cancelAnimationFrame(state.raf);
    const frames = state.frames;
    let travelled = 0;
    for (let i = 1; i < frames.length; i += 1) {
      travelled += Math.abs(frames[i]!.top - frames[i - 1]!.top);
    }
    // Where the row came to rest once the wheel was spent: the first still frame
    // after the last turn was delivered. Counting from the start instead finds
    // the 40ms gap BETWEEN two turns — three frames at 60Hz, every one of them
    // still — and calls the rest of the user's own gesture a jump.
    let rest = -1;
    for (let i = Math.max(3, state.spent); i < frames.length; i += 1) {
      const still =
        Math.abs(frames[i]!.top - frames[i - 1]!.top) <= 0.5 &&
        Math.abs(frames[i - 1]!.top - frames[i - 2]!.top) <= 0.5 &&
        Math.abs(frames[i - 2]!.top - frames[i - 3]!.top) <= 0.5;
      if (still && frames[i]!.row !== null) {
        rest = i;
        break;
      }
    }
    // From there on nothing the user did can move that row. Whatever moves it
    // is the chat moving the words under them, which is the whole fault.
    let drift = 0;
    if (rest >= 0) {
      const settled = frames[rest]!.row!;
      for (let i = rest + 1; i < frames.length; i += 1) {
        const row = frames[i]!.row;
        if (row === null) continue;
        drift = Math.max(drift, Math.abs(row - settled));
      }
    }
    // What the user actually got for their wheel. They asked for so many pixels
    // of conversation; the row they were reading must be exactly that far down the
    // pane afterwards, whatever the chat did to its own offset in between —
    // loading a page above them, measuring a row it had only guessed at, or
    // putting the pane back after either. Anything else is the words moving
    // under them, and the difference IS the jump.
    const first = frames.find((f) => f.row !== null)?.row ?? null;
    let last: number | null = null;
    for (let i = frames.length - 1; i >= 0; i -= 1) {
      if (frames[i]!.row !== null) { last = frames[i]!.row; break; }
    }
    const moved = first === null || last === null ? null : last - first;
    return { key: state.key, frames, drift, travelled, rest, moved };
  });
}

/**
 * The user wheels up and then reads, without touching anything else.
 *
 * `steps` is how the wheel is delivered. One shove lands between two frames and
 * is over before anything can be asked for; a real reader turns the wheel a
 * dozen times a second, so the page they asked for arrives WHILE they are still
 * turning it — and a pane put back underneath a scroll that is still running is
 * a different thing from one put back under a pane standing still.
 */
async function wheelsUpAndReads(
  page: Page,
  steps = 1,
  quiet = 1500,
  far = WHEEL,
  visible = false,
): Promise<Watched> {
  await page.getByTestId('transcript').hover();
  await watch(page, visible);
  for (let i = 0; i < steps; i += 1) {
    await page.mouse.wheel(0, -far / steps);
    if (i + 1 < steps) await page.waitForTimeout(40);
  }
  await page.evaluate(() => {
    const state = (window as unknown as { __smooth?: { frames: unknown[]; spent: number } }).__smooth;
    if (state) state.spent = state.frames.length;
  });
  await page.waitForTimeout(quiet);
  return stopWatch(page);
}

/**
 * Puts the user just short of the point where wheeling upward asks for an
 * older page — so the wheel that IS measured is the one that asks for it.
 *
 * Set outright rather than wheeled there: every row above the fold is measured
 * for the first time as it arrives, each one taller than the guess it replaces,
 * so the pane's offset grows almost as fast as a wheel shrinks it and the
 * travel takes minutes. None of that travel is what this case is about.
 */
async function justAboveTheMark(page: Page): Promise<void> {
  await page.evaluate(() => {
    const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
    // A page is asked for when an upward move leaves the pane within one
    // screenful of the top (drawn-transcript.tsx, `requestOlder`). Stop a
    // little above that, so nothing is asked for until the user wheels.
    box.scrollTop = box.clientHeight + 40;
  });
  await page.waitForTimeout(400);
}

/** Keep reversals and missing rows, even when the final position is correct. */
function movements(frames: Frame[]) {
  const start = frames[0]!.row;
  expect(start).not.toBeNull();
  const offsets = frames.map(frame => frame.row === null ? null : frame.row - start!);
  return offsets.filter((offset, index) => offset !== offsets[index - 1]);
}

test.describe('manual transcript scrolling', () => {
  test.setTimeout(60_000);

  test('the reading position stays fixed through streaming, work status and session errors', async ({ page, request }) => {
    const ground = await makeGround(request, 'work-status', n => 'Previous reply ' + n);
    try {
      // Use the real snapshot, then supply the events that would normally come
      // from an active session without asking a provider to run anything.
      let send!: (event: Record<string, unknown>) => void;
      await page.routeWebSocket(/\/api\/live/, socket => {
        const server = socket.connectToServer();
        let seq = 0;
        let scope = '';
        server.onMessage(raw => {
          const frame = JSON.parse(typeof raw === 'string' ? raw : gunzipSync(raw).toString());
          if (frame.tag === 'chat.snapshot') {
            scope = frame.scope;
            seq = JSON.parse(frame.data).lastSeq;
            send = event => socket.send(JSON.stringify({
              tag: 'chat', scope, data: JSON.stringify({ sessionId: scope, seq: ++seq, at: new Date().toISOString(), ...event }),
            }));
          } else if (frame.tag === 'chat' && frame.scope === scope) {
            seq = Math.max(seq, JSON.parse(frame.data).seq);
          }
          socket.send(raw);
        });
      });
      await readChat(page, ground);
      const pane = page.getByTestId('transcript');
      const working = pane.getByTestId('working-line');
      await pane.hover();
      await page.mouse.wheel(0, -240);
      await settled(page);
      const { top, end } = await place(page);
      expect(end - top).toBe(240);
      await watch(page, true);
      const state = (state: string) => send({ type: 'session.state', state, label: null, since: new Date().toISOString() });
      state('streaming');
      send({ type: 'message.started', messageId: 'status-reply', role: 'assistant' });
      send({ type: 'text.delta', messageId: 'status-reply', text: 'Checking the log.' });
      await expect(working).toBeVisible();
      await expect(pane.getByText('Checking the log.')).toBeVisible();
      send({ type: 'text.delta', messageId: 'status-reply', text: '\n\nThe tests finished.' });
      await expect(pane.getByText('The tests finished.')).toBeVisible();
      send({ type: 'message.completed', messageId: 'status-reply' });
      state('compacting');
      await expect(pane.getByTestId('compaction-progress-bar')).toBeVisible();
      state('waiting_permission');
      await expect(working).toHaveAttribute('data-waiting', 'true');
      send({ type: 'error', message: 'Connection interrupted', fatal: false });
      await expect(pane.getByText('Connection interrupted')).toBeVisible();
      state('idle');
      await expect(working).toHaveCount(0);
      await expect(pane.getByText('Connection interrupted')).toHaveCount(0);
      await settled(page);
      expect(movements((await stopWatch(page)).frames)).toEqual([0]);
    } finally {
      await ground.away();
    }
  });

  test('small upward wheel steps accumulate from the end', async ({ page, request }) => {
    const ground = await makeGround(request, 'small-steps', raggedChatSaid);
    try {
      await readChat(page, ground);
      const opened = await place(page);
      expect(opened.end - opened.top).toBe(0);
      const { frames } = await wheelsUpAndReads(page, 6, 350, 72, true);
      expect(movements(frames)).toEqual([0, 12, 24, 36, 48, 60, 72]);
    } finally {
      await ground.away();
    }
  });

  test('a live update after a small wheel step keeps the line in place', async ({ page, request }) => {
    const ground = await makeGround(request, 'near-end', raggedChatSaid);
    try {
      await readChat(page, ground);
      await page.getByTestId('transcript').hover();
      const before = await place(page);
      await watch(page, true);
      await page.mouse.wheel(0, -12);
      await page.waitForTimeout(200);
      ground.chat.says('The checks finished.');
      await expect.poll(async () => (await place(page)).loaded, { timeout: 12_000 }).toBeGreaterThan(before.loaded);
      await settled(page);
      const { frames } = await stopWatch(page);
      await page.screenshot({ path: test.info().outputPath('near-end.png') });
      expect(movements(frames)).toEqual([0, 12]);
    } finally {
      await ground.away();
    }
  });

  test('a delayed page preserves a reversal and a concurrent reply', async ({ page, request }) => {
    const ground = await makeGround(request, 'late-history', n => `Message ${n} of a long chat.`);
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    try {
      await readChat(page, ground);
      await page.route('**/api/workbench/history?*', async route => {
        const response = await route.fetch();
        await held;
        await route.fulfill({ response });
      }, { times: 1 });
      const before = await place(page);
      await page.getByTestId('transcript').hover();
      await page.mouse.wheel(0, -10_000);
      await expect(page.getByTestId('older-loading')).toBeVisible({ timeout: 5000 });
      await page.mouse.wheel(0, 150);
      await expect.poll(async () => (await place(page)).top).toBe(150);
      await page.mouse.wheel(0, -60);
      await expect.poll(async () => (await place(page)).top).toBe(90);
      await watch(page, true);
      ground.chat.says('One more message while scrolling.');
      await expect.poll(async () => (await place(page)).loaded, { timeout: 12_000 }).toBe(before.loaded + 1);
      release();
      await expect.poll(async () => (await place(page)).loaded).toBeGreaterThan(before.loaded + 1);
      await settled(page);
      const { frames } = await stopWatch(page);
      await page.screenshot({ path: test.info().outputPath('late-history.png') });
      expect(movements(frames)).toEqual([0]);
    } finally {
      release();
      await ground.away();
    }
  });

  test('continuous upward scrolling measures new rows without extra travel', async ({ page, request }) => {
    const ground = await makeGround(request, 'continuous', raggedChatSaidWithImages);
    try {
      await readChat(page, ground);
      for (let step = 0; step < 36; step++) {
        const { frames } = await wheelsUpAndReads(page, 4, 120, 400, true);
        expect(movements(frames), `step ${step + 1}`).toEqual([0, 100, 200, 300, 400]);
      }
    } finally {
      await ground.away();
    }
  });

  test('Page Up keeps the reading position through a live update', async ({ page, request }) => {
    const ground = await makeGround(request, 'keyboard', n => `Message ${n} of a long chat.`);
    try {
      await readChat(page, ground);
      const before = await place(page);
      await page.getByTestId('transcript').click({ position: { x: 48, y: 150 }, timeout: 3000 });
      await page.keyboard.press('PageUp');
      await expect.poll(async () => (await place(page)).top).toBeLessThan(before.top);
      await settled(page);
      await watch(page, true);
      ground.chat.says('A new message after Page Up.');
      await expect.poll(async () => (await place(page)).loaded, { timeout: 12_000 }).toBeGreaterThan(before.loaded);
      await settled(page);
      expect(movements((await stopWatch(page)).frames)).toEqual([0]);
    } finally {
      await ground.away();
    }
  });

  test('a failed history request can retry without moving the reading line', async ({ page, request }) => {
    const ground = await makeGround(request, 'retry', n => 'Message ' + n);
    try {
      await readChat(page, ground);
      const pane = page.getByTestId('transcript');
      const before = await place(page);
      await page.route('**/api/workbench/history?*', route => route.fulfill({ status: 503 }), { times: 1 });
      const failed = page.waitForResponse(response => response.status() === 503 && response.url().includes('/history?'));
      await pane.hover();
      await page.mouse.wheel(0, -10000);
      await failed;
      await settled(page);
      expect((await place(page)).loaded).toBe(before.loaded);
      await watch(page, true);
      await page.mouse.wheel(0, -24);
      await expect.poll(async () => (await place(page)).loaded).toBeGreaterThan(before.loaded);
      await settled(page);
      expect(movements((await stopWatch(page)).frames)).toEqual([0]);
    } finally {
      await ground.away();
    }
  });

  test('growing the composer and changing pane height keep the visible line steady', async ({ page, request }) => {
    const ground = await makeGround(request, 'resize', n => 'Message ' + n);
    try {
      await readChat(page, ground);
      const pane = page.getByTestId('transcript');
      await pane.hover();
      await page.mouse.wheel(0, -420);
      await settled(page);
      const height = () => pane.evaluate(el => el.clientHeight);
      const start = await height();
      await watch(page, true);
      await page.getByTestId('composer').fill('A longer draft. '.repeat(80));
      await expect.poll(height).toBeLessThan(start);
      const smaller = await height();
      const viewport = page.viewportSize()!;
      await page.setViewportSize({ ...viewport, height: viewport.height - 100 });
      await expect.poll(height).toBeLessThan(smaller);
      await page.getByTestId('composer').fill('');
      await page.setViewportSize(viewport);
      await expect.poll(height).toBe(start);
      await settled(page);
      expect(movements((await stopWatch(page)).frames)).toEqual([0]);
    } finally {
      await ground.away();
    }
  });

  for (const width of [390, 768, 1440]) {
    test(`history loads preserve every wheel step at width ${width}`, async ({ page, request }) => {
      const ground = await makeGround(request, `precise-${width}`, raggedChatSaidWithImages);
      try {
        await page.setViewportSize({ width, height: 850 });
        await readChat(page, ground);
        await expect(page.getByTestId('transcript')).toBeVisible();
        expect(await page.evaluate(() => window.innerWidth)).toBe(width);
        await settled(page);
        let loads = 0;
        for (let attempt = 0; attempt < 12; attempt++) {
          await justAboveTheMark(page);
          const before = await place(page);
          const { frames } = await wheelsUpAndReads(page, 8, 600, WHEEL, true);
          const start = frames[0]!.row!;
          expect(start).not.toBeNull();
          let previous = 0;
          for (const frame of frames) {
            expect(frame.row).not.toBeNull();
            const delta = frame.row! - start;
            expect(delta).toBeGreaterThanOrEqual(previous);
            expect(delta).toBeLessThanOrEqual(WHEEL);
            expect(delta % (WHEEL / 8)).toBe(0);
            previous = delta;
          }
          expect(previous).toBe(WHEEL);
          if ((await place(page)).loaded > before.loaded) loads++;
          if (loads === 2) break;
        }
        await page.screenshot({ path: test.info().outputPath(`history-${width}.png`) });
        expect(loads, 'two separate history requests must complete during wheel input').toBe(2);
      } finally {
        await ground.away();
      }
    });
  }
});

test.describe('phone transcript scrolling', () => {
  test.use({ viewport: { width: 390, height: 850 }, hasTouch: true, isMobile: true });

  test('a touch drag keeps the visible line when a delayed page arrives', async ({ page, request }) => {
    test.setTimeout(35_000);
    const ground = await makeGround(request, 'touch', n => `Message ${n} of a long chat.`);
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    try {
      await readChat(page, ground);
      const before = await place(page);
      await page.route('**/api/workbench/history?*', async route => {
        await held;
        await route.continue();
      }, { times: 1 });
      await justAboveTheMark(page);
      const pane = (await page.getByTestId('transcript').boundingBox())!;
      expect(pane.width).toBeLessThanOrEqual(390);
      const cdp = await page.context().newCDPSession(page);
      const x = pane.x + pane.width / 2;
      const y = pane.y + 85;
      const start = (await place(page)).top;
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
      for (let step = 1; step <= 10; step++) {
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: y + step * 22 }] });
      }
      await page.waitForTimeout(250);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await cdp.detach();
      await expect(page.getByTestId('older-loading')).toBeVisible({ timeout: 3000 });
      expect((await place(page)).top).toBeLessThan(start);
      await watch(page, true);
      release();
      await expect.poll(async () => (await place(page)).loaded).toBeGreaterThan(before.loaded);
      await settled(page);
      const { frames } = await stopWatch(page);
      await page.screenshot({ path: test.info().outputPath('touch.png') });
      expect(movements(frames)).toEqual([0]);
    } finally {
      release();
      await ground.away();
    }
  });
});

test.describe('scrolling up through a long chat', () => {
  test.describe.configure({ mode: 'serial' });

  // Every step of the walk below is a wheel and then a stretch of reading with
  // nothing touched, and there are two dozen of them, twice over.
  test.setTimeout(600_000);

  interface Step {
    step: number;
    drift: number;
    loaded: number;
    travelled: number;
    top: number;
    rest: number;
    moved: number | null;
    turns: number;
  }

  /**
   * Walks the user up the chat until three older pages have been loaded,
   * reading what moved at every step.
   *
   * The wheel is delivered in eight notches on one step and one shove on the next,
   * because the two are different cases: a page that arrives while the wheel is
   * still turning, and a page that arrives with the pane standing still.
   */
  async function walksUp(page: Page, ground: Ground): Promise<Step[]> {
    await readChat(page, ground);
    const opened = await place(page);
    expect(opened.loaded, 'the chat did not open on a bounded window of its history').toBeGreaterThan(0);
    expect(opened.loaded, 'the chat opened on the whole conversation, so there is nothing to load').toBeLessThan(MESSAGES);

    const worst: Step[] = [];
    let loaded = opened.loaded;
    let loads = 0;
    for (let step = 0; step < 12 && loads < 3; step += 1) {
      await justAboveTheMark(page);
      const turns = step % 2 === 0 ? 8 : 1;
      const saw = await wheelsUpAndReads(page, turns);
      const now = await place(page);
      if (now.loaded !== loaded) loads += 1;
      worst.push({
        step,
        drift: Math.round(saw.drift),
        loaded: now.loaded,
        travelled: Math.round(saw.travelled),
        top: Math.round(now.top),
        rest: saw.rest,
        moved: saw.moved === null ? null : Math.round(saw.moved),
        turns,
      });
      loaded = now.loaded;
    }
    expect(loads, 'no older page ever loaded, so nothing about loading was proved').toBeGreaterThanOrEqual(1);
    expect(
      worst.every((w) => w.rest >= 0),
      `the pane never came to rest, so nothing could be measured: ${JSON.stringify(worst)}`,
    ).toBe(true);
    return worst;
  }

  test('the row being read stays where it is while older messages arrive above it', async ({ page, request }) => {
    const ground = await makeGround(request, 'images', raggedChatSaidWithImages);
    try {
      const worst = await walksUp(page, ground);
      // eslint-disable-next-line no-console
      console.log('with images', JSON.stringify(worst));
      const jumped = worst.filter((w) => w.moved === null || Math.abs(w.moved - WHEEL) > STILL);
      expect(
        jumped,
        `the user wheeled ${WHEEL}px and the words did not follow: ${JSON.stringify(worst)}`,
      ).toEqual([]);
      const shoved = worst.filter((w) => w.drift > STILL);
      expect(
        shoved,
        `the user stopped and the words kept moving: ${JSON.stringify(worst)}`,
      ).toEqual([]);
      await page.screenshot({ path: join(SHOTS, 'bw-cdav-scrolled-up.png') });
    } finally {
      await ground.away();
    }
  });

  /**
   * The same walk with nothing in the chat but words.
   *
   * Every pixel of every row is therefore known the moment the row is drawn, so
   * anything that moves the user here is the chat measuring a row it had only
   * guessed at — not an image arriving late, which is a different fault on a
   * different card (bw-cdav.3). The rows are as ragged as before: a one-line
   * answer above a forty-line one, so the guesses are wrong by hundreds of
   * pixels and the correction has something to correct.
   */
  test('a row measured for the first time does not shove the user', async ({ page, request }) => {
    const ground = await makeGround(request, 'words', raggedChatSaid);
    try {
      const worst = await walksUp(page, ground);
      // eslint-disable-next-line no-console
      console.log('words only', JSON.stringify(worst));
      const shoved = worst.filter((w) => w.drift > STILL);
      expect(
        shoved,
        `the user was not scrolling and the words moved anyway: ${JSON.stringify(worst)}`,
      ).toEqual([]);
      const jumped = worst.filter((w) => w.moved === null || Math.abs(w.moved - WHEEL) > STILL);
      expect(
        jumped,
        `the user wheeled ${WHEEL}px and the words did not follow: ${JSON.stringify(worst)}`,
      ).toEqual([]);
      await page.screenshot({ path: join(SHOTS, 'bw-cdav-words-only.png') });
    } finally {
      await ground.away();
    }
  });

  /**
   * A long turn of the wheel through rows the chat has never measured.
   *
   * The walk above teleports the pane to the edge of the load and then wheels a
   * screenful, so it says what happens AROUND a page arriving. This says what
   * happens without one: the chat opens on its last page, so every row above the
   * fold is a guess, and the user wheels up through a thousand pixels of them.
   * Each is measured for the first time as it is drawn, most of them far from
   * the 112px the chat guessed — a forty-line answer is off by five hundred. If
   * the pane is not adjusted by exactly what the row gained, the text the user
   * is looking at shifts, and the sum of every one of those shifts is the
   * difference between the wheel delta and the actual scroll.
   */
  test('a long wheel through rows never measured gives back exactly what was asked', async ({ page, request }) => {
    const ground = await makeGround(request, 'virgin', raggedChatSaid);
    try {
      await readChat(page, ground);
      const opened = await place(page);
      // Straight up from where the chat opened, with nothing moved manually.
      // Putting the pane anywhere first draws the rows there and so measures
      // them, and a measured row is exactly what this case must not have: the
      // walk has to be the first time each of these rows is seen.

      // Kept under a paneful. A row wheeled further than the pane is tall
      // leaves it, and a row that has been removed cannot be watched — so the walk is
      // made of turns the row survives, each one taking a fresh row at the top.
      const FAR = 400;
      const seen: {
        turn: number;
        drift: number;
        travelled: number;
        rest: number;
        moved: number | null;
        loaded: number;
      }[] = [];
      for (let turn = 0; turn < 6; turn += 1) {
        const saw = await wheelsUpAndReads(page, 10, 900, FAR);
        const now = await place(page);
        seen.push({
          turn,
          drift: Math.round(saw.drift),
          travelled: Math.round(saw.travelled),
          rest: saw.rest,
          moved: saw.moved === null ? null : Math.round(saw.moved),
          loaded: now.loaded,
        });
      }
      // eslint-disable-next-line no-console
      console.log('long wheel through virgin rows', JSON.stringify(seen));
      expect(
        seen.filter((t) => t.loaded !== opened.loaded),
        `an older page arrived, so this is not only about measuring: ${JSON.stringify(seen)}`,
      ).toEqual([]);
      expect(
        seen.filter((t) => t.rest < 0),
        `the pane never came to rest: ${JSON.stringify(seen)}`,
      ).toEqual([]);
      expect(
        seen.filter((t) => t.moved === null || Math.abs(t.moved - FAR) > STILL),
        `the user wheeled ${FAR}px through rows the chat had only guessed at and the words did not follow: ${JSON.stringify(seen)}`,
      ).toEqual([]);
      expect(
        seen.filter((t) => t.drift > STILL),
        `the user stopped and the words kept moving: ${JSON.stringify(seen)}`,
      ).toEqual([]);
      await page.screenshot({ path: join(SHOTS, 'bw-cdav-virgin-rows.png') });
    } finally {
      await ground.away();
    }
  });
});
