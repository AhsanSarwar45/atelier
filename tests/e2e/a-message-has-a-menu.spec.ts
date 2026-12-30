/**
 * A right-click on a message, or its Message actions button on a phone, opens a
 * menu of what can be done with it, and "Copy message" puts its words on the clipboard
 * (bw-yszdw). In the open chat the menu also resends their own message, puts it
 * back in the box to edit, quotes a message in reply and copies a link that
 * opens the chat at it; and Select all in the box on an Android phone stays in
 * the box (bw-drvtr).
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-message-has-a-menu.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Locator, type Page } from '@playwright/test';

import { hear, insideTheApp, messages, VERSION } from './fixture-android-app';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-message-menu');
const SHOTS = 'tests/results/a-message-has-a-menu';
const LINE = 'Hello, say you read this.';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

let project: Project | undefined;
let sessionId = '';

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', {
    data: { name: 'message menu fixture', path: ROOT, isTest: true },
  });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
  const started = await request.post('/api/workbench/command', {
    data: {
      type: 'session.start',
      projectId: project.id,
      projectPath: project.path,
      provider: 'claude',
      permissionMode: 'bypassPermissions',
    },
  });
  expect(started.ok(), await started.text()).toBe(true);
  sessionId = ((await started.json()) as { id: string }).id;
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

async function openChat(page: Page) {
  // The provider update notice of the computer this runs on covers the foot of the page.
  await page.route('**/api/providers/updates*', (route) => route.fulfill({ json: [] }));
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${sessionId}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
}

/** The Message actions button under a message: beside its box, in the same row. */
const actionsOf = (message: Locator) => message.locator('xpath=..').getByTestId('message-actions');

test.describe.serial('the message menu', () => {
  test('a right-click copies the message', async ({ page, context }) => {
    test.setTimeout(180_000);
    mkdirSync(SHOTS, { recursive: true });
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await openChat(page);
    await page.getByTestId('composer').fill(LINE);
    await page.getByTestId('send-button').click();
    const reply = page.getByTestId('assistant-message').filter({ hasText: `read: ${LINE}` });
    await expect(reply).toHaveCount(1, { timeout: 60_000 });

    await reply.click({ button: 'right', position: { x: 40, y: 12 } });
    const menu = page.getByTestId('message-menu');
    await expect(menu).toBeVisible();
    await expect(page.getByTestId('message-menu-copy-selection')).toHaveCount(0);
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/right-click.png` });
    await page.getByTestId('message-menu-copy').click();
    await expect(menu).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain(`read: ${LINE}`);

    // Selected words are offered on their own.
    await reply.locator('p').first().selectText();
    await reply.click({ button: 'right', position: { x: 40, y: 12 } });
    await expect(page.getByTestId('message-menu-copy-selection')).toBeVisible();
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/right-click-with-selection.png` });
    await page.getByTestId('message-menu-copy-selection').click();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain(`read: ${LINE}`);
  });

  test('Copy message keeps its links for a rich paste', async ({ page, context }) => {
    test.setTimeout(180_000);
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await openChat(page);
    const linked = 'Finish [KEY-2321](https://linear.app/wq/issue/KEY-2321) and **ship** it, then say you read this.';
    await page.getByTestId('composer').fill(linked);
    await page.getByTestId('send-button').click();
    const reply = page.getByTestId('assistant-message').filter({ hasText: 'read: Finish KEY-2321' });
    await expect(reply).toHaveCount(1, { timeout: 60_000 });

    await reply.click({ button: 'right', position: { x: 4, y: 4 } });
    await page.getByTestId('message-menu-copy').click();
    await expect(page.getByTestId('message-menu')).toHaveCount(0);
    // The write is asynchronous, so the clipboard is read once it holds HTML.
    await expect.poll(() => page.evaluate(async () => (await navigator.clipboard.read())[0]?.types ?? [])).toContain('text/html');
    const copied = await page.evaluate(async () => {
      const [item] = await navigator.clipboard.read();
      return {
        html: await (await item.getType('text/html')).text(),
        text: await (await item.getType('text/plain')).text(),
      };
    });
    expect(copied.html).toContain('<a href="https://linear.app/wq/issue/KEY-2321">KEY-2321</a>');
    expect(copied.html).toContain('<strong>ship</strong>');
    expect(copied.text).toContain('read: Finish KEY-2321 and ship it, then say you read this.');
  });

  test('a long press on a phone selects, and Message actions opens the menu', async ({ browser }) => {
    test.setTimeout(120_000);
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    const page = await context.newPage();
    await openChat(page);
    const reply = page.getByTestId('assistant-message').filter({ hasText: `read: ${LINE}` });
    await expect(reply).toHaveCount(1, { timeout: 60_000 });
    await page.evaluate(() => navigator.clipboard.writeText(''));

    const box = (await reply.boundingBox())!;
    const at = { x: box.x + 30, y: box.y + box.height / 2 };
    const cdp = await context.newCDPSession(page);
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [at] });
    await page.waitForTimeout(800);
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await page.waitForTimeout(400);
    await expect(page.getByTestId('message-menu')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/long-press.png` });

    // The button answers a 44px target around its own middle, and nothing of
    // the message is under it.
    const button = actionsOf(reply);
    const middle = (await button.boundingBox())!;
    const answers = await button.evaluate((el, reach) => {
      const { left, top, width, height } = el.getBoundingClientRect();
      const [x, y] = [left + width / 2, top + height / 2];
      return [[0, 0], [-reach, 0], [reach, 0], [0, -reach], [0, reach]].map(([dx, dy]) => el.contains(document.elementFromPoint(x + dx!, y + dy!)));
    }, 20);
    expect(answers).toEqual([true, true, true, true, true]);
    expect(middle.x + middle.width).toBeLessThanOrEqual(390);

    await button.tap();
    await expect(page.getByTestId('message-menu')).toBeVisible();
    await expect(page.getByTestId('message-menu-copy-selection')).toHaveCount(0);
    await page.getByTestId('message-menu-copy').tap();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain(`read: ${LINE}`);
    await context.close();
  });

  test('selected words copy as Markdown', async ({ page, context }) => {
    test.setTimeout(120_000);
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await openChat(page);
    const reply = page.getByTestId('assistant-message').filter({ hasText: 'read: Finish KEY-2321' });
    await expect(reply).toHaveCount(1, { timeout: 60_000 });
    await reply.locator('p').first().selectText();
    await reply.click({ button: 'right', position: { x: 4, y: 4 } });
    await expect(page.getByTestId('message-menu-copy-selection')).toBeVisible();
    await expect(page.getByTestId('message-menu-copy-selection-markdown')).toBeVisible();
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/right-click-selection-copies.png` });
    await page.getByTestId('message-menu-copy-selection-markdown').click();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain('[KEY-2321](https://linear.app/wq/issue/KEY-2321) and **ship** it');
  });

  test('copying on a phone keeps the whole selection and every address', async ({ browser }) => {
    test.setTimeout(120_000);
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    const page = await context.newPage();
    await openChat(page);
    const reply = page.getByTestId('assistant-message').filter({ hasText: 'read: Finish KEY-2321' });
    await expect(reply).toHaveCount(1, { timeout: 60_000 });
    const open = async () => {
      await actionsOf(reply).tap();
      await expect(page.getByTestId('message-menu')).toBeVisible();
    };
    const copied = async () => {
      await expect.poll(() => page.evaluate(async () => (await navigator.clipboard.read())[0]?.types ?? [])).toContain('text/html');
      return page.evaluate(async () => {
        const [item] = await navigator.clipboard.read();
        return {
          html: await (await item.getType('text/html')).text(),
          text: await (await item.getType('text/plain')).text(),
        };
      });
    };
    const clear = () => page.evaluate(() => navigator.clipboard.writeText(''));

    await clear();
    await open();
    await expect(page.getByTestId('message-menu-copy-markdown')).toBeVisible();
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/phone-menu.png` });
    await page.getByTestId('message-menu-copy-markdown').tap();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain('[KEY-2321](https://linear.app/wq/issue/KEY-2321)');

    // Tapped again while the last menu fades out, the menu opens and stays open.
    await open();
    await page.waitForTimeout(400);
    await expect(page.getByTestId('message-menu')).toBeVisible();
    await page.getByTestId('message-menu-copy').tap();
    const message = await copied();
    expect(message.html).toContain('<a href="https://linear.app/wq/issue/KEY-2321">KEY-2321</a>');
    expect(message.text).toContain('Finish KEY-2321 (https://linear.app/wq/issue/KEY-2321) and ship it');

    // A selection extended after it began is copied as it ends up.
    await clear();
    const words = reply.locator('p').first();
    await words.evaluate((p) => {
      const selection = getSelection()!;
      const last = p.lastChild!;
      selection.setBaseAndExtent(p.firstChild!, 0, p.firstChild!, 5);
      selection.extend(last, last.textContent!.indexOf('then'));
    });
    await open();
    await expect(page.getByTestId('message-menu-copy-selection')).toBeVisible();
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/phone-selection.png` });
    await page.getByTestId('message-menu-copy-selection').tap();
    const selection = await copied();
    expect(selection.text).toMatch(/^Agent \d+ read: Finish KEY-2321 \(https:\/\/linear\.app\/wq\/issue\/KEY-2321\) and ship it,$/);
    expect(selection.html).toContain('<a href="https://linear.app/wq/issue/KEY-2321">');

    // The browser's own Copy.
    await clear();
    await words.selectText();
    await page.evaluate(() => document.execCommand('copy'));
    const native = await copied();
    expect(native.text).toContain('Finish KEY-2321 (https://linear.app/wq/issue/KEY-2321) and ship it');
    expect(native.html).toContain('<a href="https://linear.app/wq/issue/KEY-2321">');
    await context.close();
  });

  test('the Android app has Quote and Copy as Markdown in its own selection menu', async ({ browser }) => {
    test.setTimeout(120_000);
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    const page = await context.newPage();
    await insideTheApp(page);
    await openChat(page);
    const reply = page.getByTestId('assistant-message').filter({ hasText: 'read: Finish KEY-2321' });
    await expect(reply).toHaveCount(1, { timeout: 60_000 });
    const offers = async () => (await messages(page)).filter((one) => one.type === 'selection').at(-1)?.actions;
    const select = () => reply.locator('p').first().evaluate((p) => {
      const last = p.lastChild!;
      getSelection()!.setBaseAndExtent(p.firstChild!, p.firstChild!.textContent!.indexOf('Finish'), last, last.textContent!.indexOf(', then'));
    });
    const selected = () => page.evaluate(() => getSelection()!.toString());
    const markdown = 'Finish [KEY-2321](https://linear.app/wq/issue/KEY-2321) and **ship** it';

    await select();
    await expect.poll(offers).toEqual(['quote', 'copy-markdown']);
    await expect(page.getByTestId('message-menu')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/app-selection.png` });
    await hear(page, { type: 'selection', action: 'copy-markdown' });
    await expect.poll(async () => (await messages(page)).find((one) => one.type === 'copy')).toEqual({ type: 'copy', text: markdown });
    expect(await selected()).toBe('');
    await expect.poll(offers).toEqual([]);

    await select();
    await expect.poll(offers).toEqual(['quote', 'copy-markdown']);
    await hear(page, { type: 'selection', action: 'quote' });
    await expect(page.getByTestId('composer')).toHaveValue(`> ${markdown}\n\n`);
    await page.screenshot({ path: `${SHOTS}/app-quoted.png` });

    // Copy message goes through the app too, with its links.
    await actionsOf(reply).tap();
    await page.getByTestId('message-menu-copy').tap();
    await expect.poll(async () => (await messages(page)).filter((one) => one.type === 'copy').at(-1)?.html)
      .toContain('<a href="https://linear.app/wq/issue/KEY-2321">KEY-2321</a>');
    await page.getByTestId('composer').fill('');
    expect(VERSION).toBeGreaterThanOrEqual(4);
    await context.close();
  });

  test('resend, edit, quote and link', async ({ page, context }) => {
    test.setTimeout(180_000);
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await openChat(page);
    const mine = page.getByTestId('user-message').filter({ hasText: LINE });
    const replies = page.getByTestId('assistant-message').filter({ hasText: `read: ${LINE}` });
    await expect(mine).toHaveCount(1, { timeout: 60_000 });
    const composer = page.getByTestId('composer');

    // Edit and resend: the words go back in the box, nothing is sent yet.
    await mine.click({ button: 'right', position: { x: 30, y: 12 } });
    await page.waitForTimeout(400);
    await page.screenshot({ path: `${SHOTS}/own-message-menu.png` });
    await page.getByTestId('message-menu-edit').click();
    await expect(composer).toHaveValue(LINE);
    await expect(mine).toHaveCount(1);

    // Quote in reply: added after what is there, as a quote.
    await replies.first().click({ button: 'right', position: { x: 30, y: 12 } });
    await page.getByTestId('message-menu-quote').click();
    // The scripted agent repeats all it was sent, which for a chat's first
    // message ends with the server's note on the chat's ledger topics.
    const said = LINE.replace(/[.,]/g, '\\$&');
    await expect(composer).toHaveValue(new RegExp(`^${said}\\n\\n> Agent \\d+ read: ${said}(<atelier_ledger>\\n(> .*\\n)*> </atelier_ledger>)?\\n\\n$`));
    await page.waitForTimeout(300);
    await page.screenshot({ path: `${SHOTS}/quoted.png` });

    // Resend: the same words go out again as a new message, and the box keeps
    // what is in it.
    const before = await composer.inputValue();
    await mine.first().click({ button: 'right', position: { x: 30, y: 12 } });
    await page.getByTestId('message-menu-resend').click();
    await expect(mine).toHaveCount(2, { timeout: 30_000 });
    await expect(replies).toHaveCount(2, { timeout: 60_000 });
    await expect(composer).toHaveValue(before);
    // Escape in the box never trades what is in it for the resent words.
    await page.locator('.cm-content').first().press('Escape');
    await expect(composer).toHaveValue(before);
    await page.screenshot({ path: `${SHOTS}/resent.png` });

    // Copy link to message: opening it lands on that message, marked.
    await replies.first().click({ button: 'right', position: { x: 30, y: 12 } });
    await page.getByTestId('message-menu-copy-link').click();
    const link = await page.evaluate(() => navigator.clipboard.readText());
    expect(link).toMatch(/\/project\?id=.+&tab=chat&chat=.+&message=.+/);
    await page.goto('/');
    await page.goto(link);
    const marked = page.locator('[data-found]');
    await expect(marked).toHaveCount(1, { timeout: 30_000 });
    await expect(marked.getByTestId('assistant-message')).toContainText(`read: ${LINE}`);
    await page.screenshot({ path: `${SHOTS}/opened-from-link.png` });
  });

  test('Select all in the box on an Android phone stays in the box', async ({ browser }) => {
    test.setTimeout(120_000);
    const context = await browser.newContext({
      userAgent: 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36',
      viewport: { width: 412, height: 915 },
      isMobile: true,
      hasTouch: true,
    });
    const page = await context.newPage();
    await openChat(page);
    await expect(page.getByTestId('assistant-message').first()).toBeVisible({ timeout: 60_000 });
    const box = page.locator('.cm-content').first();
    await box.click();
    await page.keyboard.insertText('only these words');
    // The phone's Select all runs the browser's own select-all command.
    const cdp = await context.newCDPSession(page);
    await cdp.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', key: 'a', code: 'KeyA', windowsVirtualKeyCode: 65, modifiers: 2, commands: ['selectAll'] });
    await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'a', code: 'KeyA', windowsVirtualKeyCode: 65, modifiers: 2 });
    const seen = await page.evaluate(() => ({
      selected: getSelection()?.toString() ?? '',
      // The plain editing host is what keeps a select-all inside the box.
      editContext: Boolean((document.querySelector('.cm-content') as HTMLElement & { editContext?: unknown }).editContext),
      supported: 'EditContext' in window,
    }));
    expect(seen.supported).toBe(true);
    expect(seen.editContext).toBe(false);
    expect(seen.selected).toBe('only these words');
    await context.close();
  });
});
