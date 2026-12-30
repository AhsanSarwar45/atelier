import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { expect, test } from '@playwright/test';

/**
 * End-to-end verification of per-item timestamps across every transcript item
 * kind on desktop and phone viewports.
 *
 * Set CAPTURE_BEFORE=1 to capture baseline screenshots prior to implementation.
 */

const RUN = process.env.WORKBENCH_E2E_RUN!;
const DATABASE = join(process.env.ATELIER_DATA_DIR!, 'workbench.db');
const SHOTS = process.env.TIMESTAMP_SHOTS_DIR ?? join(process.cwd(), 'tests', 'results', 'transcript-timestamps');
const BEFORE_MODE = process.env.CAPTURE_BEFORE === '1';

const CHAT_ID = 'task-127-transcript-timestamps-chat';

function seedRealisticChat(project: { id: string; path: string }): void {
  const now = new Date();
  const todayAt = (hours: number, minutes: number) => {
    const d = new Date(now);
    d.setHours(hours, minutes, 12, 0);
    return d;
  };
  const t1 = todayAt(9, 10);
  const t2 = todayAt(9, 11);
  const t3 = todayAt(9, 12);
  const t4 = todayAt(9, 13);
  const t5 = todayAt(9, 14);
  const t6 = todayAt(9, 15);
  const t7 = todayAt(9, 16);
  const t8 = todayAt(9, 17);
  const t9 = todayAt(9, 18);

  const items: Array<{ key: string; json: Record<string, unknown> }> = [
    {
      key: 'message:m-user-1',
      json: {
        kind: 'message',
        id: 'm-user-1',
        role: 'user',
        text: 'Can you check the transcript layout and run the unit tests?',
        images: [],
        comparisons: [],
        widgets: [],
        done: true,
        parentId: null,
        composedHere: true,
        at: t1.getTime(),
      },
    },
    {
      key: 'thinking:th-1',
      json: {
        kind: 'thinking',
        id: 'th-1',
        text: 'Inspecting transcript row components and checking how timestamps fit on narrow screens.',
        done: true,
        parentId: null,
        at: t2.getTime(),
      },
    },
    {
      key: 'tool:tool-1',
      json: {
        kind: 'tool',
        id: 'tool-1',
        name: 'Read',
        title: 'Read src/workbench/transcript-rows.tsx',
        status: 'ok',
        seconds: 1,
        startedAt: t3.getTime(),
        endedAt: t3.getTime() + 1400,
        at: t3.getTime(),
        summary: null,
        parentId: null,
        diff: null,
        input: { file_path: 'src/workbench/transcript-rows.tsx' },
        output: 'ok',
      },
    },
    {
      key: 'note:note-1',
      json: {
        kind: 'note',
        id: 'note-1',
        rank: 'note',
        noteKind: 'retry',
        text: 'Retrying request (1 of 2)',
        body: 'Upstream returned 503',
        family: 'waiting',
        audience: 'you',
        at: t4.getTime(),
      },
    },
    {
      key: 'note:note-2',
      json: {
        kind: 'note',
        id: 'note-2',
        rank: 'note',
        noteKind: 'retry',
        text: 'Retrying request (2 of 2)',
        body: 'Succeeded on retry',
        family: 'waiting',
        audience: 'you',
        at: t5.getTime(),
      },
    },
    {
      key: 'ask:ask-1',
      json: {
        kind: 'ask',
        id: 'ask-1',
        toolName: 'Bash',
        title: 'Run vitest suite',
        options: [{ id: 'allow', label: 'Allow', kind: 'allow_once' }],
        chosen: 'allow',
        parentId: null,
        askedBy: null,
        at: t6.getTime(),
      },
    },
    {
      key: 'message:m-auto-1',
      json: {
        kind: 'message',
        id: 'm-auto-1',
        role: 'user',
        text: 'Workflow moved task to in progress',
        images: [],
        comparisons: [],
        widgets: [],
        done: true,
        parentId: null,
        from: { kind: 'workflow', label: 'Workflow moved task to in progress' },
        at: t7.getTime(),
      },
    },
    {
      key: 'message:m-assistant-1',
      json: {
        kind: 'message',
        id: 'm-assistant-1',
        role: 'assistant',
        text: 'Merged. Main now points at this commit:\n\n```sh\ngit rev-parse main\nac1282c5bdd1\n```',
        images: [],
        comparisons: [],
        widgets: [],
        done: true,
        parentId: null,
        at: t8.getTime(),
      },
    },
    {
      key: 'message:m-assistant-2',
      json: {
        kind: 'message',
        id: 'm-assistant-2',
        role: 'assistant',
        text: 'Everything looks clean. The unit tests pass and the transcript rows align at both desktop and phone widths.',
        images: [],
        comparisons: [],
        widgets: [],
        done: true,
        parentId: null,
        at: t9.getTime(),
      },
    },
  ];

  const db = new DatabaseSync(DATABASE);
  db.exec('PRAGMA busy_timeout = 5000');
  try {
    db.exec('BEGIN IMMEDIATE');
    db.prepare(
      `INSERT INTO session
         (id, provider, project_id, project_path, cwd, permission_mode, title,
          state, origin, created_at, last_active_at, last_spoke_at)
       VALUES (?,?,?,?,?,?,?,?,?,?,?,?)`,
    ).run(
      CHAT_ID,
      'claude',
      project.id,
      project.path,
      project.path,
      'default',
      'Transcript timestamps verification',
      'dormant',
      'app',
      t1.toISOString(),
      t8.toISOString(),
      t8.toISOString(),
    );

    const insertItem = db.prepare(
      `INSERT INTO transcript_item (session_id, item_key, position, updated_seq, visible, json)
       VALUES (?, ?, ?, ?, 1, ?)`,
    );
    items.forEach((entry, index) => {
      insertItem.run(CHAT_ID, entry.key, index + 1, index + 1, JSON.stringify(entry.json));
    });

    db.prepare(
      `INSERT INTO transcript_projection (session_id, projected_seq, reset_seq, fold_version, event_seq)
       VALUES (?, ?, 0, 3, ?)`,
    ).run(CHAT_ID, items.length, items.length);

    db.exec('COMMIT');
  } finally {
    db.close();
  }
}

test('transcript timestamps render cleanly across desktop and phone viewports', async ({ browser, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });

  const fixturePath = join(RUN, 'transcript-timestamps-project');
  rmSync(fixturePath, { recursive: true, force: true });
  mkdirSync(fixturePath, { recursive: true });

  const created = await request.post('/api/projects', {
    data: { name: 'Transcript Timestamps Test', path: fixturePath },
  });
  expect(created.status(), await created.text()).toBe(201);
  const project = (await created.json()) as { id: string; path: string };

  const desktopContext = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const phoneContext = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });

  try {
    // The provider update notice of the computer this runs on covers the foot of the page.
    for (const context of [desktopContext, phoneContext]) {
      await context.route('**/api/providers/updates*', (route) => route.fulfill({ json: [] }));
    }
    seedRealisticChat(project);

    // Desktop view
    const page = await desktopContext.newPage();
    await page.goto(`/project?id=${project.id}&tab=chat`);
    const chatRow = page.locator(`[data-testid="restore-row"][data-row-key="${CHAT_ID}"]`);
    await expect(chatRow.getByTestId('row-name')).toBeVisible({ timeout: 30_000 });
    await chatRow.getByTestId('row-name').click();
    await expect(page.getByTestId('assistant-message').last()).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('tool-row')).toBeVisible();
    await expect(page.getByTestId('thinking-block')).toBeVisible();
    await expect(page.getByTestId('note-row')).toBeVisible();
    await expect(page.getByTestId('permission-card')).toBeVisible();
    await expect(page.getByTestId('automated-message')).toBeVisible();
    const chatUrl = page.url();

    if (BEFORE_MODE) {
      await page.screenshot({ path: join(SHOTS, 'before-desktop.png') });
    } else {
      const times = page.getByTestId('item-time');
      // 8 visible rows (user, thinking, tool, folded note, permission, automated, code-block reply, prose reply)
      await expect(times).toHaveCount(8);
      await expect(page.getByTestId('message-footer')).toHaveCount(0);
      const desktopOverflow = await page.evaluate(() => {
        const el = document.querySelector('[data-testid="transcript"]') as HTMLElement | null;
        return el ? el.scrollWidth - el.clientWidth : 0;
      });
      expect(desktopOverflow, 'desktop transcript must not overflow horizontally').toBeLessThanOrEqual(1);
      // Verify the prose reply's timestamp sits inline (position: absolute) without overlapping text,
      // while the code-block reply's timestamp sits in a thin strip below the block (position: static).
      const layoutCheck = await page.evaluate(() => {
        const userMsg = document.querySelector('[data-testid="user-message"]');
        const userStamp = userMsg?.querySelector('[data-message-stamp]');
        const userP = userMsg?.querySelector('.prose p:last-child');
        const assistants = document.querySelectorAll('[data-testid="assistant-message"]');
        const codeStamp = assistants[0]?.querySelector('[data-message-stamp]');
        const proseMsg = assistants[1];
        const proseTime = proseMsg?.querySelector('[data-testid="item-time"]');
        const proseP = proseMsg?.querySelector('.prose p:last-child');
        if (!userStamp || !userP || !codeStamp || !proseTime || !proseP) return { ok: false };
        const userStampRect = userStamp.getBoundingClientRect();
        const userPRect = userP.getBoundingClientRect();
        const tRect = proseTime.getBoundingClientRect();
        const range = document.createRange();
        range.selectNodeContents(proseP);
        let overlaps = false;
        for (const r of Array.from(range.getClientRects())) {
          if (r.left < tRect.right && r.right > tRect.left && r.top < tRect.bottom && r.bottom > tRect.top) {
            overlaps = true;
          }
        }
        return {
          ok: true,
          userPos: getComputedStyle(userStamp).position,
          userSameLine: userStampRect.top >= userPRect.top - 2 && userStampRect.bottom <= userPRect.bottom + 4,
          codePos: getComputedStyle(codeStamp).position,
          overlaps,
        };
      });
      expect(layoutCheck).toEqual({ ok: true, userPos: 'absolute', userSameLine: true, codePos: 'static', overlaps: false });
      await page.screenshot({ path: join(SHOTS, 'after-desktop.png') });

      // Right-click message context menu shows full localized date/time
      await page.getByTestId('assistant-message').last().click({ button: 'right', position: { x: 40, y: 12 } });
      await expect(page.getByTestId('message-menu-time')).toBeVisible();
      await page.waitForTimeout(250);
      await page.screenshot({ path: join(SHOTS, 'after-desktop-menu.png') });
      await page.keyboard.press('Escape');
    }

    // Phone view (pointer: coarse via Playwright mobile emulation)
    const phone = await phoneContext.newPage();
    await phone.goto(chatUrl);
    await expect(phone.getByTestId('assistant-message').last()).toBeVisible({ timeout: 30_000 });
    await expect(phone.getByTestId('tool-row')).toBeVisible();
    await phone.waitForTimeout(450);

    if (BEFORE_MODE) {
      await phone.screenshot({ path: join(SHOTS, 'before-phone.png') });
    } else {
      const phoneTimes = phone.getByTestId('item-time');
      await expect(phoneTimes).toHaveCount(8);
      await expect(phone.getByTestId('message-footer')).toHaveCount(0);
      const phoneOverflow = await phone.evaluate(() => {
        const el = document.querySelector('[data-testid="transcript"]') as HTMLElement | null;
        return el ? el.scrollWidth - el.clientWidth : 0;
      });
      expect(phoneOverflow, 'phone transcript must not overflow horizontally').toBeLessThanOrEqual(1);
      await phone.screenshot({ path: join(SHOTS, 'after-phone.png') });

      // Verify the in-box timestamp acts as a 44px touch target and opens the menu.
      const lastReply = phone.getByTestId('assistant-message').last();
      const actionBtn = lastReply.getByTestId('message-actions');
      await expect(actionBtn).toBeVisible();
      const reach = await actionBtn.evaluate((el) => {
        const { left, top, width, height } = el.getBoundingClientRect();
        const [x, y] = [left + width / 2, top + height / 2];
        return [[0, 0], [-20, 0], [20, 0], [0, -20], [0, 20]].map(([dx, dy]) =>
          el.contains(document.elementFromPoint(x + dx!, y + dy!)),
        );
      });
      expect(reach, 'touch timestamp button must answer a 44px hit target').toEqual([true, true, true, true, true]);
      await actionBtn.tap();
      await expect(phone.getByTestId('message-menu')).toBeVisible();
      await expect(phone.getByTestId('message-menu-time')).toBeVisible();
      await phone.waitForTimeout(250);
      await phone.screenshot({ path: join(SHOTS, 'after-phone-menu.png') });
    }
  } finally {
    await desktopContext.close();
    await phoneContext.close();
    await request.delete(`/api/projects/${project.id}`);
    rmSync(fixturePath, { recursive: true, force: true });
  }
});
