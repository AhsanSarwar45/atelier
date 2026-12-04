import { randomUUID } from 'node:crypto';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { PARENT_CARD, discardFixture, makeFixtureProject } from './fixture-project';
import {
  SUBAGENT_AGENT,
  SUBAGENT_SAID,
  longChatSaid,
  raggedChatSaid,
  writeChatWithSubagent,
  writeLongChat,
  type LongChat,
} from './fixture-record';

/**
 * How a chat scrolls.
 *
 * It used to put its own end back in view on every change to the transcript and
 * never ask where the user was — and an answer arriving rewrites the
 * conversation on every word of it, so reading history while the agent talked
 * meant being dragged back down several times a second (bw-n6yh).
 *
 * Written rather than driven: what is proved here is a reader's place in the
 * pane while messages arrive, and a record another program appends to produces
 * arrivals on demand, one at a time, without paying for an agent or waiting on
 * one. The conversation is long on purpose — a pane the whole chat fits inside
 * has no history to scroll up into and nothing to prove.
 *
 * A place is never checked as a number alone. The window of messages a chat
 * draws is anchored at its end, so it can take rows off its own top as new ones
 * arrive: the pane would not have moved a pixel and the user would be looking
 * at different words. So every case here names the row being read and asks
 * where THAT row is afterwards.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/chat-scroll.spec.ts
 */

/** Where a run leaves its proof. */
const SHOTS = 'tests/results';

/** Opening a chat off disk is a file read plus a wake. */
const HELLO_MS = 120_000;

/** How close to the end still counts as being at it, in pixels of slack. */
const AT_THE_END = 6;

/** How far a row may drift down the pane and still count as where it was. */
const STAYED = 4;

const RUN = join(__dirname, '..', '.workbench-run-scroll');

/** One row of the conversation, whichever of the two said it. */
const MESSAGE = '[data-testid$="-message"]';

/** Where a case keeps its own project, so the run stays parallel. */
function ground(name: string): string {
  return join(RUN, name);
}

async function projectAt(request: APIRequestContext, name: string, path: string): Promise<{ id: string }> {
  const listed = (await (await request.get('/api/projects?include_test=true')).json()) as { id: string; path: string }[];
  const found = listed.find((p) => p.path === path);
  if (found) return found;
  const made = await request.post('/api/projects', { data: { name, path, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  return (await made.json()) as { id: string };
}

interface Ground {
  projectId: string;
  /** Where the project itself is, for a fixture that writes its own record. */
  cwd: string;
  /** Writes one more long conversation into this project. */
  longChat: (count?: number, said?: (n: number) => string) => LongChat;
  away: () => Promise<void>;
}

/** A project of this case's own, with nothing in it yet. */
async function makeGround(request: APIRequestContext, name: string): Promise<Ground> {
  const where = ground(name);
  const project = join(where, 'project');
  discardFixture(where);
  mkdirSync(where, { recursive: true });
  makeFixtureProject(project, join(where, 'reporting'));
  const listed = await projectAt(request, `workbench-scroll-${name}`, project);
  const written: LongChat[] = [];
  return {
    projectId: listed.id,
    cwd: project,
    longChat: (count = 120, said?: (n: number) => string) => {
      const chat = writeLongChat({ cwd: project, sessionId: randomUUID(), count, said });
      written.push(chat);
      return chat;
    },
    away: async () => {
      written.forEach((c) => c.remove());
      await request.delete(`/api/projects/${listed.id}`);
    },
  };
}

/** Opens the chat page of a project, on its list of past conversations. */
async function openChatList(page: Page, projectId: string): Promise<void> {
  await page.goto(`/project?id=${projectId}&tab=chat`);
  await expect(page.getByTestId('chat-sidebar')).toBeVisible({ timeout: HELLO_MS });
}

/** Clicks one conversation open and waits until the whole of it is on the page. */
async function readChat(page: Page, chat: LongChat): Promise<void> {
  const row = page.locator(`[data-testid="restore-row"][data-external-id="${chat.sessionId}"]`);
  await row.waitFor({ timeout: HELLO_MS });
  await row.getByTestId('row-name').click();
  await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });
  // The last thing said is what a chat opens on, so its arrival is the whole
  // conversation being there to scroll.
  await expect(page.getByTestId('transcript').getByText(`Message ${chat.count - 1} of a `).first()).toBeVisible({
    timeout: HELLO_MS,
  });
  await settled(page);
}

/** Where the pane is, how far it can go, and how many rows are drawn in it. */
async function place(page: Page): Promise<{ top: number; end: number; rows: number }> {
  return page.evaluate(() => {
    const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
    // Virtualization keeps one height-bearing wrapper in the DOM. Count the
    // complete loaded item window, not only its currently mounted row subset.
    const transcript = document.querySelector('[data-testid="virtual-transcript"]') as HTMLElement | null;
    const rows = Number(transcript?.dataset.totalItems ?? 0);
    return { top: box.scrollTop, end: box.scrollHeight - box.clientHeight, rows };
  });
}

/** How far the end of the conversation is from the bottom of what they can see. */
async function offTheEnd(page: Page): Promise<number> {
  const now = await place(page);
  return now.end - now.top;
}

/** Waits until nothing more is arriving and nothing more is being drawn. */
async function settled(page: Page, still = 400, most = 30_000): Promise<void> {
  const until = Date.now() + most;
  let was = await place(page);
  while (Date.now() < until) {
    await page.waitForTimeout(still);
    const now = await place(page);
    if (now.rows === was.rows && now.end === was.end) return;
    was = now;
  }
}

/** The row the user has at the top of the pane, and how far down it sits. */
async function reading(page: Page): Promise<{ text: string; at: number }> {
  return page.evaluate((message: string) => {
    const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
    const seen = box.getBoundingClientRect();
    const row = [...document.querySelectorAll(message)].find((r) => r.getBoundingClientRect().top > seen.top + 8);
    return { text: row?.textContent ?? '', at: row ? row.getBoundingClientRect().top - seen.top : 0 };
  }, MESSAGE);
}

/** Where that same row is now, or nothing if it is no longer drawn at all. */
async function stillAt(page: Page, said: string): Promise<number | null> {
  return page.evaluate(
    ({ message, text }: { message: string; text: string }) => {
      const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
      const row = [...document.querySelectorAll(message)].find((r) => (r.textContent ?? '') === text);
      return row ? row.getBoundingClientRect().top - box.getBoundingClientRect().top : null;
    },
    { message: MESSAGE, text: said },
  );
}

/** The user takes the pane somewhere themselves, wheel and all. */
async function readerScrolls(page: Page, by: number): Promise<void> {
  await page.getByTestId('transcript').hover();
  await page.mouse.wheel(0, by);
  await page.waitForTimeout(300);
  if (by < 0) {
    expect(await offTheEnd(page), 'the wheel did not take the pane off the end of the conversation').toBeGreaterThan(
      200,
    );
  }
}

/** Whether a message is inside the part of the pane the user can see. */
async function inView(page: Page, text: string): Promise<boolean> {
  return page.evaluate(
    ({ message, said }: { message: string; said: string }) => {
      const box = document.querySelector('[data-testid="transcript"]') as HTMLElement;
      const row = [...document.querySelectorAll(message)].find((e) => (e.textContent ?? '').includes(said));
      if (!row) return false;
      const seen = box.getBoundingClientRect();
      const mine = row.getBoundingClientRect();
      return mine.bottom <= seen.bottom + 2 && mine.bottom >= seen.top;
    },
    { message: MESSAGE, said: text },
  );
}

/**
 * Where the way back is drawn.
 *
 * It floats over the conversation's own bottom corner, which is where every
 * chat draws it. For a while it had a strip of its own below the conversation
 * instead, to keep it off the last line of text (bw-n6yh.9); a whole row of
 * empty screen between the conversation and the box you type in costs more than
 * the corner of one line it sits over, and the manager asked for it floating
 * (bw-n6yh.13). So what is checked is that it floats, and that it floats at the
 * conversation's own right edge rather than out in the margin of a wide window.
 */
async function floats(page: Page): Promise<{ below: number; above: number; margin: number }> {
  return page.evaluate(() => {
    const pill = document.querySelector('[data-testid="back-to-now"]')?.getBoundingClientRect();
    const pane = document.querySelector('[data-testid="transcript"]')?.getBoundingClientRect();
    if (!pill || !pane) return { below: 9999, above: 9999, margin: 9999 };
    return {
      // How far past the bottom of the conversation it hangs, and past its top.
      below: pill.bottom - pane.bottom,
      above: pane.top - pill.top,
      margin: pane.right - pill.right,
    };
  });
}

/**
 * How far the conversation can be pushed sideways, and by what.
 *
 * A pane that scrolls up and down scrolls sideways too the moment anything in
 * it reaches past its own right edge, and the user gets a page that slides
 * under them while they read.
 */
async function sideways(page: Page, testId = 'transcript'): Promise<{ by: number; widest: string }> {
  return page.evaluate((paneId) => {
    const pane = document.querySelector(`[data-testid="${paneId}"]`) as HTMLElement;
    const edge = pane.getBoundingClientRect().left + pane.clientWidth - parseFloat(getComputedStyle(pane).paddingRight);
    let worst = { past: 0, what: 'nothing' };
    const look = (el: Element) => {
      const box = el.getBoundingClientRect();
      const past = box.right - edge;
      // Only what is laid out wide, not what scrolls inside its own frame: a
      // block of code is meant to have its own bar.
      if (box.width > 0 && past > worst.past && getComputedStyle(el).overflowX === 'visible') {
        worst = {
          past,
          what: `${el.tagName.toLowerCase()}[${el.getAttribute('data-testid') ?? '-'}] ${(el.className?.toString?.() ?? '').slice(0, 90)}`,
        };
      }
      for (const child of el.children) look(child);
    };
    const rows = pane.querySelector('[data-testid="transcript-rows"]') ?? pane;
    look(rows);
    return { by: pane.scrollWidth - pane.clientWidth, widest: `${worst.what} (${worst.past.toFixed(0)}px past)` };
  }, testId);
}

/** How much dead screen sits between the conversation and the box you type in. */
async function gap(page: Page): Promise<number> {
  return page.evaluate(() => {
    const pane = document.querySelector('[data-testid="transcript"]')?.getBoundingClientRect();
    const box = document.querySelector('[data-testid="composer-frame"]')?.getBoundingClientRect();
    if (!pane || !box) return -1;
    return box.top - pane.bottom;
  });
}

/**
 * Says `many` more things into the record, and waits for the transcript to
 * contain them all.
 *
 * When the user is in history the newest rows intentionally are not mounted:
 * the virtualizer only draws the viewport and its overscan.  The complete
 * loaded window is exposed on the height-bearing transcript instead, so wait
 * on that count here.  The cases below separately prove that the newest row is
 * mounted and visible after returning to the end.
 */
async function arrives(page: Page, chat: LongChat, many: number): Promise<string> {
  const before = (await place(page)).rows;
  let last = '';
  for (let n = 0; n < many; n += 1) last = chat.says();
  await expect
    .poll(async () => (await place(page)).rows, { timeout: HELLO_MS })
    .toBeGreaterThanOrEqual(before + many);
  await settled(page);
  return last;
}

/** Every frame the pane is drawn in, from the moment the page begins loading. */
async function watchEveryFrame(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const seen: { top: number; end: number }[] = [];
    (window as unknown as { seen: typeof seen }).seen = seen;
    const look = () => {
      const box = document.querySelector('[data-testid="transcript"]');
      if (box instanceof HTMLElement) {
        (window as unknown as { seen: typeof seen }).seen.push({
          top: box.scrollTop,
          end: box.scrollHeight - box.clientHeight,
        });
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
}

/** What was seen since the last look, and the counting starts again. */
async function framesSince(page: Page): Promise<{ top: number; end: number }[]> {
  return page.evaluate(() => {
    const win = window as unknown as { seen: { top: number; end: number }[] };
    const was = win.seen;
    win.seen = [];
    return was;
  });
}

/** Every frame worth judging was drawn at the end of the conversation. */
function neverAwayFromTheEnd(frames: { top: number; end: number }[], what: string): void {
  const deep = frames.filter((f) => f.end > 200);
  expect(deep.length, `the conversation never had a height worth scrolling (${what})`).toBeGreaterThan(3);
  const worst = Math.max(...deep.map((f) => f.end - f.top));
  if (worst > AT_THE_END) {
    const off = deep.map((f, at) => ({ at, off: f.end - f.top, end: f.end })).filter((f) => f.off > AT_THE_END);
    console.log(`${what}: ${off.length} of ${deep.length} frames off the end`, JSON.stringify(off.slice(0, 12)));
  }
  expect(worst, `the pane was drawn away from the end of the conversation (${what})`).toBeLessThanOrEqual(AT_THE_END);
}

/**
 * Goes where a search result goes: the chat, at one of its messages. Through
 * the browser's own history, which the app's router follows, so the step lands
 * in the history exactly as the search panel's own push does.
 */
async function jumpTo(page: Page, session: string, n: number): Promise<void> {
  await page.evaluate(
    ({ session, message }) => {
      const q = new URLSearchParams(location.search);
      q.set('chat', session);
      q.set('message', message);
      history.pushState(null, '', `/project?${q.toString()}`);
    },
    { session, message: `long-u${n}` },
  );
}

/** Opens another chat from the list, and waits for it the way a reader would. */
async function openOther(page: Page, chat: LongChat): Promise<void> {
  await readChat(page, chat);
  expect(await offTheEnd(page), 'a chat never opened before did not open at its end').toBeLessThanOrEqual(AT_THE_END);
}

test.describe('how a chat scrolls', () => {
  // Opening a hundred-message conversation off disk, then waiting on messages
  // arriving one at a time, is minutes rather than the default half-minute.
  //
  // One at a time, too: five conversations opening at once are five whole-record
  // reads on the sidecar's one thread, and a run where all five simply never
  // opened is the answer that gives (chat-agents.spec.ts does the same).
  test.describe.configure({ mode: 'default', timeout: 300_000 });

  /**
   * A page resolves its project by filtering the plain project list in the
   * browser, and a fixture project is marked as a test one so it stays off the
   * owner's dashboard — which would leave it invisible to its own tab as well,
   * and no chat screen would ever mount. So this page's own asking for that
   * list asks for test projects too, the same rewrite the report cases use
   * (report-answer.spec.ts).
   */
  test.beforeEach(async ({ page }) => {
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') {
        await route.continue();
        return;
      }
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
  });

  test('reloads the durable chat list without waiting for provider discovery', async ({ page, request }) => {
    const kept = await makeGround(request, 'list-fast');
    try {
      const chat = kept.longChat();
      await openChatList(page, kept.projectId);
      // Opening once imports the external offer into the shared durable store.
      // A reload must draw that stored row before the slower provider index is
      // reconciled, which is the cold-list path the user waits on.
      await readChat(page, chat);

      const began = performance.now();
      await page.reload();
      const row = page.locator(`[data-testid="restore-row"][data-external-id="${chat.sessionId}"]`);
      await row.waitFor();
      const elapsed = performance.now() - began;
      expect(elapsed, `the saved chat list took ${elapsed.toFixed(1)}ms to return`).toBeLessThan(1_000);

      // The shared Button used for the name must preserve the native button's
      // inherited type. The control-library migration accidentally applied
      // its xs preset here, shrinking every chat name from 14px to 12px and
      // changing its line box even though no screen typography was intended
      // to change.
      const type = await row.getByTestId('row-name').evaluate((name) => {
        const own = getComputedStyle(name);
        const parent = getComputedStyle(name.parentElement!);
        return {
          size: own.fontSize,
          weight: own.fontWeight,
          line: own.lineHeight,
          family: own.fontFamily,
          parentSize: parent.fontSize,
          parentWeight: parent.fontWeight,
          parentLine: parent.lineHeight,
          parentFamily: parent.fontFamily,
        };
      });
      expect(type).toEqual({
        size: '14px',
        weight: type.parentWeight,
        line: type.parentLine,
        family: type.parentFamily,
        parentSize: '14px',
        parentWeight: type.parentWeight,
        parentLine: type.parentLine,
        parentFamily: type.parentFamily,
      });
    } finally {
      await kept.away();
    }
  });

  /**
   * A chat is read from its end, and it is there before the first frame: a pane
   * that starts at the top and is moved afterwards shows the history flying
   * past, which is a page loading rather than a conversation opening. Switching
   * to another conversation is that same moment again, and is checked with it.
   */
  test('opens at the end, and was never drawn anywhere else', async ({ page, request }) => {
    const kept = await makeGround(request, 'opens');
    try {
      const first = kept.longChat();
      const second = kept.longChat();
      await watchEveryFrame(page);

      await openChatList(page, kept.projectId);
      await readChat(page, first);
      neverAwayFromTheEnd(await framesSince(page), 'opening');
      expect(await inView(page, longChatSaid(first.count - 1)), 'the newest message is not on the screen').toBe(true);
      await page.screenshot({ path: `${SHOTS}/chat-scroll-opens-at-the-end.png` });

      await readChat(page, second);
      neverAwayFromTheEnd(await framesSince(page), 'switching');
      expect(await inView(page, longChatSaid(second.count - 1)), 'the other chat did not open at its end').toBe(true);
    } finally {
      await kept.away();
    }
  });

  /**
   * The whole of the fault this job was opened for: reading history while the
   * conversation grows. The row being read must not move, and must not be taken
   * off the page either (bw-n6yh.2, bw-n6yh.7).
   */
  test('leaves the user alone while they are reading history', async ({ page, request }) => {
    const kept = await makeGround(request, 'history');
    try {
      const chat = kept.longChat();
      await openChatList(page, kept.projectId);
      await readChat(page, chat);

      await readerScrolls(page, -1200);
      const was = await place(page);
      const read = await reading(page);
      expect(was.end - was.top, 'the wheel did not move the pane off the end').toBeGreaterThan(200);
      expect(read.text, 'nothing was being read at the top of the pane').not.toBe('');

      await arrives(page, chat, 20);
      const now = await place(page);
      expect(
        Math.abs(now.top - was.top),
        'twenty messages arriving moved the pane the user was reading in',
      ).toBeLessThanOrEqual(2);
      const after = await stillAt(page, read.text);
      expect(after, 'the row that was being read was taken off the page').not.toBeNull();
      expect(
        Math.abs((after ?? 0) - read.at),
        'twenty messages arriving moved the words the user was reading',
      ).toBeLessThanOrEqual(STAYED);
      await page.screenshot({ path: `${SHOTS}/chat-scroll-reading-history.png` });

      // And back at the end it follows again, message by message.
      await page.getByTestId('back-to-now').click();
      await expect.poll(() => offTheEnd(page), { timeout: 10_000 }).toBeLessThanOrEqual(AT_THE_END);
      for (let n = 0; n < 3; n += 1) {
        const said = await arrives(page, chat, 1);
        expect(await inView(page, said), `the message that arrived was not in view (${n})`).toBe(true);
      }
    } finally {
      await kept.away();
    }
  });

  /**
   * Growth that adds no message: an image waiting to be sent grows the box the user
   * types in under the conversation, and the window itself changes size. Both
   * move the end without a word being said, and both must leave them wherever they
   * is looking — at the end if that is where they were, and on their own row if not.
   */
  test('holds the end through growing that adds no message', async ({ page, request }) => {
    const kept = await makeGround(request, 'growing');
    try {
      const chat = kept.longChat();
      await openChatList(page, kept.projectId);
      await readChat(page, chat);

      // An image waiting to go: the tray under the typing box appears and the
      // conversation above it loses that much room.
      await page.getByTestId('image-input').setInputFiles({
        name: 'dot.png',
        mimeType: 'image/png',
        buffer: Buffer.from(
          'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
          'base64',
        ),
      });
      await expect(page.getByTestId('attachment-thumb')).toBeVisible();
      await page.waitForTimeout(400);
      expect(
        await offTheEnd(page),
        'the typing box growing under the conversation left its end off the screen',
      ).toBeLessThanOrEqual(AT_THE_END);

      await page.setViewportSize({ width: 1100, height: 620 });
      await page.waitForTimeout(400);
      expect(await offTheEnd(page), 'the window resizing left the end off the screen').toBeLessThanOrEqual(AT_THE_END);
      // And it is still FOLLOWING the end, not merely sitting at it: a resize
      // moves the pane without the user touching anything, and reading that
      // as them scrolling away is how the chat quietly stopped following.
      await expect(
        page.getByTestId('back-to-now'),
        'the window resizing made the chat stop following its own end',
      ).toHaveAttribute('data-shown', 'no');
      expect(
        await inView(page, longChatSaid(chat.count - 1)),
        'the end was in the right place and the newest message still was not on the screen',
      ).toBe(true);
      await page.screenshot({ path: `${SHOTS}/chat-scroll-growing.png` });

      // And none of it moves a reader who is not at the end.
      await readerScrolls(page, -1200);
      const read = await reading(page);
      expect(read.text, 'nothing was being read at the top of the pane').not.toBe('');
      await page.getByTestId('attachment-remove').click();
      await page.waitForTimeout(400);
      const after = await stillAt(page, read.text);
      expect(after, 'the row that was being read was taken off the page').not.toBeNull();
      expect(
        Math.abs((after ?? 0) - read.at),
        'the typing box shrinking dragged a reader who was reading history',
      ).toBeLessThanOrEqual(STAYED);
    } finally {
      await kept.away();
    }
  });

  /**
   * The way back. A chat that quietly stops following its own end has to say so,
   * or a reader who scrolled up has no way of knowing anything more was said.
   */
  test('says what arrived while they were away, and takes one click back to now', async ({ page, request }) => {
    const kept = await makeGround(request, 'back');
    try {
      const chat = kept.longChat();
      await openChatList(page, kept.projectId);
      await readChat(page, chat);

      const back = page.getByTestId('back-to-now');
      await expect(back, 'the way back was drawn while the end was already in view').toHaveAttribute(
        'data-shown',
        'no',
      );

      await readerScrolls(page, -1200);
      await expect(back).toHaveAttribute('data-shown', 'yes');
      await expect(back, 'nothing had arrived, and it counted something').toHaveAttribute('data-missed', '0');

      const said = await arrives(page, chat, 7);
      await expect(back).toHaveAttribute('data-missed', '7');
      await expect(page.getByTestId('back-to-now-count')).toHaveText('7');
      await page.screenshot({ path: `${SHOTS}/chat-scroll-back-to-now.png` });
      const drawn = await floats(page);
      const where = `bottom ${drawn.below.toFixed(0)}, top ${drawn.above.toFixed(0)}, right ${drawn.margin.toFixed(0)}`;
      expect(drawn.below, `the way back hangs below the conversation (${where})`).toBeLessThanOrEqual(1);
      expect(drawn.above, `the way back is drawn above the conversation (${where})`).toBeLessThanOrEqual(1);
      expect(drawn.below, `the way back is not at the conversation's bottom corner (${where})`).toBeGreaterThan(-80);
      expect(drawn.margin, `the way back floats out in the window margin (${where})`).toBeLessThan(40);
      expect(drawn.margin, `the way back is drawn off the right of the conversation (${where})`).toBeGreaterThan(-1);
      expect(
        await gap(page),
        'a row of empty screen sits between the conversation and the box you type in',
      ).toBeLessThan(40);

      await back.click();
      await expect.poll(() => offTheEnd(page), { timeout: 10_000 }).toBeLessThanOrEqual(AT_THE_END);
      expect(await inView(page, said), 'the newest message is not on the screen').toBe(true);
      await expect(back).toHaveAttribute('data-shown', 'no');
      await expect(back).toHaveAttribute('data-missed', '0');
    } finally {
      await kept.away();
    }
  });

  /**
   * Older messages arrive ABOVE where the user is looking, and a pane that
   * does nothing about it slides the words they are reading down the screen by
   * however tall they are.
   */
  test('leaves the read row where it was when older messages arrive', async ({ page, request }) => {
    const kept = await makeGround(request, 'older');
    try {
      const chat = kept.longChat();
      await openChatList(page, kept.projectId);
      await readChat(page, chat);

      const before = await place(page);
      // All the way up, which is where the older ones are asked for.
      await page.getByTestId('transcript').hover();
      for (let n = 0; n < 12; n += 1) await page.mouse.wheel(0, -1500);
      await page.waitForTimeout(600);
      const read = await reading(page);
      expect(read.text, 'nothing was being read at the top of the pane').not.toBe('');
      await expect
        .poll(async () => (await place(page)).rows, { message: 'no older messages ever arrived', timeout: HELLO_MS })
        .toBeGreaterThan(before.rows);
      await settled(page);

      // Reaching the head repeatedly eventually reaches the first turn; no
      // invisible zero-height sentinel or one-shot latch may impose a limit.
      for (let n = 0; n < 12 && (await page.getByText(longChatSaid(0), { exact: true }).count()) === 0; n += 1) {
        await page.mouse.wheel(0, -1500);
        await page.waitForTimeout(250);
      }
      await expect(page.getByText(longChatSaid(0), { exact: true })).toHaveCount(1);
      await expect(page.getByTestId('transcript').locator('[data-testid="user-message"]')).not.toHaveCount(0);

      const after = await stillAt(page, read.text);
      expect(after, 'the row that was being read is no longer drawn').not.toBeNull();
      expect(
        Math.abs((after ?? 0) - read.at),
        'older messages arriving pushed the row the user was on down the screen',
      ).toBeLessThanOrEqual(STAYED);
      await page.screenshot({ path: `${SHOTS}/chat-scroll-older-messages.png` });
    } finally {
      await kept.away();
    }
  });

  /**
   * A conversation only scrolls one way. A subagent's words now live in the
   * subagent's own pane rather than burying the manager's turn. That pane still
   * has to contain every full-width message inside its right edge; otherwise
   * the user gets a page that slides under them while they read (bw-n6yh.14,
   * bw-pukk.1).
   */
  test('never scrolls sideways, whoever said the message', async ({ page, request }) => {
    const kept = await makeGround(request, 'wide');
    const written = writeChatWithSubagent({ cwd: kept.cwd, sessionId: randomUUID(), card: PARENT_CARD });
    try {
      await openChatList(page, kept.projectId);
      const listed = page.locator(`[data-testid="restore-row"][data-external-id="${written.sessionId}"]`);
      await listed.waitFor({ timeout: HELLO_MS });
      await listed.getByTestId('row-name').click();
      await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });
      // Finished subagents stay behind one explicit control. Open the subagent's
      // row and measure the pane where its complete conversation now belongs.
      await page.getByTestId('toggle-stopped-agents').click();
      const subagent = page.locator(`[data-testid="subagent-row"][data-agent="${SUBAGENT_AGENT}"]`);
      await expect(subagent).toBeVisible({ timeout: HELLO_MS });
      await subagent.getByTestId('subagent-open').click();
      await expect(page.getByTestId('agent-view-said')).toContainText(SUBAGENT_SAID, { timeout: HELLO_MS });
      await settled(page);

      const off = await sideways(page, 'agent-view-said');
      expect(off.by, `the subagent conversation scrolls ${off.by}px sideways; widest is ${off.widest}`).toBe(0);
    } finally {
      written.remove();
      await kept.away();
    }
  });

  /**
   * A chat already opened comes back where it was left, and one never opened
   * comes up at its end — whether it is opened from the list or come back to
   * with Back.
   */
  test('comes back where it was left, and a chat never opened opens at its end', async ({ page, request }) => {
    const kept = await makeGround(request, 'return');
    try {
      const first = kept.longChat(120, raggedChatSaid);
      const second = kept.longChat();
      const third = kept.longChat();
      await openChatList(page, kept.projectId);
      await readChat(page, first);
      await readerScrolls(page, -2400);
      await settled(page);
      const read = await reading(page);
      expect(read.text, 'nothing was being read at the top of the pane').not.toBe('');

      await openOther(page, second);
      await page.goBack();
      await expect.poll(() => stillAt(page, read.text), { timeout: HELLO_MS }).not.toBeNull();
      await settled(page);
      expect(
        Math.abs((await stillAt(page, read.text))! - read.at),
        'Back did not return the chat to where it was left',
      ).toBeLessThanOrEqual(STAYED);
      await expect(page.getByTestId('back-to-now')).toHaveAttribute('data-shown', 'yes');
      await page.screenshot({ path: `${SHOTS}/chat-scroll-comes-back-where-left.png` });

      // Opened again from the list, it is the same place.
      await openOther(page, third);
      const row = page.locator(`[data-testid="restore-row"][data-external-id="${first.sessionId}"]`);
      await row.getByTestId('row-name').click();
      await expect.poll(() => stillAt(page, read.text), { timeout: HELLO_MS }).not.toBeNull();
      await settled(page);
      expect(
        Math.abs((await stillAt(page, read.text))! - read.at),
        'opening the chat again from the list did not return it to where it was left',
      ).toBeLessThanOrEqual(STAYED);
    } finally {
      await kept.away();
    }
  });

  /**
   * A search opens a chat at the message it found, far back in a chat whose
   * rows below it have never been measured. The way back to now must reach
   * the end all the same, and the jump itself is not a place in the history:
   * Back returns the chat to where it was last read, not to the match.
   */
  test('a jump to a message is not kept in the history, and the way back from it reaches the end', async ({
    page,
    request,
  }) => {
    const kept = await makeGround(request, 'jump');
    try {
      const chat = kept.longChat(160, raggedChatSaid);
      const other = kept.longChat();
      await openChatList(page, kept.projectId);
      await readChat(page, chat);
      const session = new URL(page.url()).searchParams.get('chat')!;
      await readChat(page, other);

      await jumpTo(page, session, 60);
      const found = page.locator('[data-found]');
      await expect(found).toContainText('Message 60 of a ragged conversation', { timeout: HELLO_MS });
      await expect(found).toBeInViewport();

      const back = page.getByTestId('back-to-now');
      await expect(back).toHaveAttribute('data-shown', 'yes');
      await back.click();
      await expect.poll(() => offTheEnd(page), { timeout: 10_000 }).toBeLessThanOrEqual(AT_THE_END);
      await settled(page);
      expect(await offTheEnd(page), 'the way back stopped short of the end').toBeLessThanOrEqual(AT_THE_END);
      await expect(back).toHaveAttribute('data-shown', 'no');
      await page.screenshot({ path: `${SHOTS}/chat-scroll-back-from-a-jump.png` });
      await expect(page, 'the match is still in the address, so Back returns to it').not.toHaveURL(/[?&]message=/);

      // Read somewhere else, go to another chat, and come back.
      await readerScrolls(page, -1500);
      await settled(page);
      const read = await reading(page);
      await openOther(page, other);
      await page.goBack();
      await expect.poll(() => stillAt(page, read.text), { timeout: HELLO_MS }).not.toBeNull();
      await settled(page);
      expect(
        Math.abs((await stillAt(page, read.text))! - read.at),
        'Back returned to the match instead of where the chat was last read',
      ).toBeLessThanOrEqual(STAYED);
      await expect(page.locator('[data-found]')).toHaveCount(0);
    } finally {
      await kept.away();
    }
  });
});
