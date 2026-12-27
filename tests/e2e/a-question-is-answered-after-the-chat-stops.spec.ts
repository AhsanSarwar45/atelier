/**
 * A question stays open after its chat stops, and answering it sends the
 * answer as a message, which wakes the chat. A question that takes several
 * answers shows its options.
 *
 * The scripted agent asks two questions in the form Claude's adapter sends.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-question-is-answered-after-the-chat-stops.spec.ts
 *
 * THE_QUESTION_CLOSES=1 takes the screenshots of the build before the fix.
 */
import { mkdirSync, renameSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const SHOTS = 'tests/results';
const CLOSES = Boolean(process.env.THE_QUESTION_CLOSES);
const SHOT = (name: string) => `${SHOTS}/question-after-stop-${name}-${CLOSES ? 'before' : 'after'}.png`;
const ASK = 'Please ask which database and which checks.';
const SIZES = { desktop: { width: 1280, height: 900 }, phone: { width: 390, height: 844 } } as const;

/** A chat in a project of its own, on screen with the two questions open. */
async function withQuestions(
  name: string,
  { page, request }: { page: Page; request: APIRequestContext },
  run: (chat: { sessionId: string; root: string; command: (data: Record<string, unknown>) => Promise<void> }) => Promise<void>,
) {
  test.setTimeout(180_000);
  test.skip(!process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'), 'needs the scripted ACP agent; see the comment above');
  const root = join(__dirname, '..', `.workbench-run-question-after-stop-${name}`);
  rmSync(root, { recursive: true, force: true });
  mkdirSync(root, { recursive: true });
  await page.route(/\/api\/(projects|workbench\/notifications)(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  // This computer's own provider CLIs may be out of date, and that notice covers Stop.
  await page.route(/\/api\/providers\/updates/, (route) => route.fulfill({ json: [] }));
  const command = async (data: Record<string, unknown>) => {
    const answer = await request.post('/api/workbench/command', { data });
    expect(answer.ok(), await answer.text()).toBe(true);
  };
  let projectId: string | undefined;
  try {
    const made = await request.post('/api/projects', { data: { name: `question after stop ${name}`, path: root, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    const project = (await made.json()) as { id: string; path: string };
    projectId = project.id;
    const started = await request.post('/api/workbench/command', {
      data: { type: 'session.start', projectId: project.id, projectPath: project.path, provider: 'claude', permissionMode: 'bypassPermissions' },
    });
    expect(started.ok(), await started.text()).toBe(true);
    const sessionId = ((await started.json()) as { id: string }).id;
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${sessionId}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
    await command({ type: 'prompt.send', sessionId, text: ASK });
    await expect(page.getByTestId('question-card')).toHaveAttribute('data-question-state', 'open', { timeout: 60_000 });
    await run({ sessionId, root, command });
  } finally {
    if (projectId) await request.delete(`/api/projects/${projectId}`, { timeout: 10_000 }).catch(() => undefined);
    rmSync(root, { recursive: true, force: true });
    rmSync(`${root}-moved`, { recursive: true, force: true });
  }
}

/** Nothing in the open questions is wider than the screen. */
async function fits(page: Page) {
  const wide = await page.getByTestId('pin-answers').evaluate((card) =>
    [card, ...card.querySelectorAll('*')].filter((part) => part.getBoundingClientRect().right > window.innerWidth + 1).length);
  expect(wide, 'parts of the question are cut off').toBe(0);
}

for (const [size, viewport] of Object.entries(SIZES)) {
  test(`Stop leaves the question open and its answer wakes the chat (${size})`, async ({ page, request }) => {
    await page.setViewportSize(viewport);
    await withQuestions(size, { page, request }, async () => {
      const card = page.getByTestId('question-card');
      const pin = page.getByTestId('pin-answers');
      await expect(pin).toBeVisible();
      await pin.getByRole('checkbox').last().scrollIntoViewIfNeeded();
      await page.screenshot({ path: SHOT(`several-answers-${size}`) });
      if (CLOSES) {
        await page.getByTestId('stop-button').click();
        await expect(page.getByTestId('stop-button')).toHaveCount(0, { timeout: 15_000 });
        await page.waitForTimeout(1_500);
        await page.screenshot({ path: SHOT(`stopped-question-${size}`) });
        return;
      }
      for (const option of ['Unit tests', 'Browser tests', 'Benchmarks']) {
        await expect(pin.getByRole('checkbox', { name: option })).toBeVisible();
      }
      await fits(page);

      await page.getByTestId('stop-button').click();
      await expect(page.getByTestId('stop-button')).toHaveCount(0, { timeout: 15_000 });
      await expect(card).toHaveAttribute('data-question-state', 'open');
      await expect(pin).toBeVisible();

      // Answered with the keyboard alone on the desktop, by touch on a phone.
      const database = pin.getByRole('radio', { name: 'CockroachDB' });
      const unit = pin.getByRole('checkbox', { name: 'Unit tests' });
      const browser = pin.getByRole('checkbox', { name: 'Browser tests' });
      const answer = pin.getByRole('button', { name: 'Answer' });
      if (size === 'desktop') {
        await pin.getByRole('radio', { name: 'PostgreSQL' }).focus();
        // Held as a finger holds it: the radio group moves its focus in a timer
        // and selects only while the arrow key is still down.
        await page.keyboard.press('ArrowDown', { delay: 100 });
        await unit.focus();
        await page.keyboard.press('Space');
        await page.keyboard.press('Tab');
        await expect(browser).toBeFocused();
        await page.keyboard.press('Space');
      } else {
        await database.click();
        await unit.click();
        await browser.click();
      }
      await expect(database).toBeChecked();
      await expect(unit).toBeChecked();
      await expect(browser).toBeChecked();
      await page.screenshot({ path: SHOT(`stopped-question-${size}`) });
      if (size === 'desktop') {
        await answer.focus();
        await page.keyboard.press('Enter');
      } else {
        await answer.click();
      }

      await expect(card).toHaveAttribute('data-question-state', 'resolved', { timeout: 30_000 });
      await expect(card).toContainText('CockroachDB');
      await expect(card).toContainText('Unit tests, Browser tests');
      await expect(pin).toHaveCount(0);
      const read = page.getByTestId('assistant-message').filter({ hasText: 'My answers to your questions:' });
      await expect(read).toHaveCount(1, { timeout: 30_000 });
      await expect(read).toContainText('Database: CockroachDB');
      await expect(read).toContainText('Checks: Unit tests, Browser tests');
      await expect(page.getByText('You answered: Database, Checks')).toBeVisible();
      await page.screenshot({ path: SHOT(`answered-${size}`) });
    });
  });
}

test('the agent that is still waiting gets the answer itself', async ({ page, request }) => {
  test.skip(CLOSES, 'the build before the fix shows no options to choose');
  await page.setViewportSize(SIZES.desktop);
  await withQuestions('waiting', { page, request }, async () => {
    const pin = page.getByTestId('pin-answers');
    await pin.getByRole('radio', { name: 'PostgreSQL' }).click();
    await pin.getByRole('checkbox', { name: 'Unit tests' }).click();
    await pin.getByRole('checkbox', { name: 'Benchmarks' }).click();
    await pin.getByRole('button', { name: 'Answer' }).click();
    await expect(page.getByTestId('assistant-message').filter({ hasText: 'Given:' }))
      .toContainText('{"question_0":"PostgreSQL","question_1":["Unit tests","Benchmarks"]}', { timeout: 30_000 });
    await expect(page.getByText('My answers to your questions:')).toHaveCount(0);
  });
});

test('a closed chat keeps its question after a reload, and says why an answer could not be sent', async ({ page, request }) => {
  test.skip(CLOSES, 'the build before the fix closes the question');
  await page.setViewportSize(SIZES.desktop);
  await withQuestions('closed', { page, request }, async ({ sessionId, root, command }) => {
    await command({ type: 'session.close', sessionId });
    await page.reload();
    const pin = page.getByTestId('pin-answers');
    await expect(pin).toBeVisible({ timeout: 30_000 });
    const bell = page.getByRole('button', { name: 'Notifications: 1' });
    await bell.click();
    await expect(page.getByTestId('tray-row')).toHaveCount(1);
    await expect(page.getByTestId('tray-row')).toContainText('Question: Database');
    await page.screenshot({ path: SHOT('notification'), animations: 'disabled' });
    await page.keyboard.press('Escape');
    await pin.getByRole('radio', { name: 'PostgreSQL' }).click();
    await pin.getByRole('checkbox', { name: 'Unit tests' }).click();

    // The agent cannot start in a folder that is gone.
    renameSync(root, `${root}-moved`);
    await pin.getByRole('button', { name: 'Answer' }).click();
    const alert = pin.getByRole('alert');
    await expect(alert).toBeVisible({ timeout: 30_000 });
    await expect(pin.getByRole('checkbox', { name: 'Unit tests' })).toBeChecked();
    await alert.scrollIntoViewIfNeeded();
    await page.screenshot({ path: SHOT('failed-answer') });

    renameSync(`${root}-moved`, root);
    await pin.getByRole('button', { name: 'Answer' }).click();
    await expect(page.getByTestId('question-card')).toHaveAttribute('data-question-state', 'resolved', { timeout: 30_000 });
    await expect(page.getByTestId('assistant-message').filter({ hasText: 'Database: PostgreSQL' })).toHaveCount(1, { timeout: 30_000 });
    // What is left to read is that the chat finished.
    await bell.click();
    await expect(page.getByTestId('tray-row')).toHaveAttribute('data-notification-type', 'update');
  });
});
