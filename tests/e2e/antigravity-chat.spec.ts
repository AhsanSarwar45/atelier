/**
 * Antigravity from the first click to a finished turn, and its place in the
 * settings: the same screens as every other provider, with what is its own.
 *
 * Its program is a stand-in that sends the messages the real one sent, so no
 * network, account or model is needed.
 *
 *   mkdir -p "$PWD/tests/.agy-fake"
 *   PATH="$PWD/server/tests/fixtures/keyring:$PATH" \
 *   AGY_PATH="$PWD/server/tests/fixtures/agy/agy" AGY_FAKE_DIR="$PWD/tests/.agy-fake" \
 *     scripts/workbench-e2e.sh tests/e2e/antigravity-chat.spec.ts
 */
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const FAKE = process.env.AGY_FAKE_DIR ?? '';
const HOME = resolve(process.env.ATELIER_ANTIGRAVITY_HOME ?? '');
/** Save the screen once its transitions are over. */
async function shoot(page: Page, name: string) {
  await page.waitForTimeout(500);
  await page.screenshot({ path: join(process.env.SHOTS ?? 'tests/results', `antigravity-${name}.png`) });
}
// Wide enough for the pickers to stand in the message box beside both side panels.
const DESKTOP = { width: 1600, height: 900 };
const PHONE = { width: 390, height: 844 };

// The tests share the stand-in's folder, so one runs after another.
test.describe.configure({ mode: 'default' });

test.beforeEach(async ({ page }) => {
  test.skip(!FAKE, 'needs the stand-in for Antigravity; see the comment above');
  test.setTimeout(150_000);
  writeFileSync(join(FAKE, 'keyring.json'), JSON.stringify({ email: 'first@example.com', plan: 'Google AI Pro' }));
  // The run's own home starts signed out, so that no real keyring is asked. The stand-in has its own.
  expect(HOME.startsWith(resolve(process.env.WORKBENCH_E2E_RUN ?? 'no-run') + sep), `${HOME} is the run's own`).toBe(true);
  rmSync(join(HOME, 'antigravity-cli/cache/antigravity-keyring-unavailable'), { force: true });
  await page.setViewportSize(DESKTOP);
  // This computer's own provider CLIs may be out of date, and that notice covers buttons.
  await page.route(/\/api\/providers\/updates/, (route) => route.fulfill({ json: [] }));
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

/** A repository with a hook and an MCP server of its own, as a project of the app. */
async function withRepository(name: string, request: APIRequestContext, run: (project: { id: string; path: string }) => Promise<void>) {
  const root = join(__dirname, '..', `.workbench-run-antigravity-${name}`);
  rmSync(root, { recursive: true, force: true });
  mkdirSync(join(root, '.agents'), { recursive: true });
  writeFileSync(join(root, '.agents/hooks.json'), JSON.stringify({ hooks: { SessionStart: [{ hooks: [{ type: 'command', command: 'echo started' }] }] } }));
  writeFileSync(join(root, '.agents/mcp_config.json'), JSON.stringify({ mcpServers: { notes: { command: 'true', args: ['--stdio'] } } }));
  execFileSync('git', ['init', '-q', '-b', 'main', root]);
  const made = await request.post('/api/projects', { data: { name: `antigravity ${name}`, path: root, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string; path: string };
  try {
    await run(project);
  } finally {
    await request.delete(`/api/projects/${project.id}`);
    rmSync(root, { recursive: true, force: true });
  }
}

async function say(page: Page, text: string) {
  await page.getByTestId('composer-frame').locator('.cm-content').click();
  await page.keyboard.type(text);
  await page.getByTestId('send-button').click();
}

const transcript = (page: Page) => page.getByTestId('transcript');

test('a chat asks about the repository, works, asks, plans and stops at a limit', async ({ page, request }) => {
  await withRepository('chat', request, async (project) => {
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await page.getByTestId('new-chat').first().click();
    await page.getByTestId('new-chat-provider-antigravity').click();
    await page.mouse.move(0, 0);
    await shoot(page, 'new-chat');
    await page.getByRole('button', { name: 'Start chat' }).click();

    // Nothing of the repository runs before it is trusted.
    const trust = page.getByTestId('permission-card');
    await expect(trust).toContainText('.agents/hooks.json', { timeout: 60_000 });
    await expect(trust).toContainText('.agents/mcp_config.json');
    await shoot(page, 'trust');
    await page.getByTestId('chat-right-rail-toggle').click();
    await page.setViewportSize(PHONE);
    await shoot(page, 'trust-phone');
    await page.setViewportSize(DESKTOP);
    await page.getByTestId('chat-right-rail-toggle').click();
    await trust.getByRole('button', { name: 'Trust and start' }).click();

    // Its models are Google's only.
    await say(page, 'SCENE-HELLO');
    await expect(transcript(page)).toContainText('Hello from Gemini.', { timeout: 60_000 });
    await page.getByTestId('model-picker').click();
    const models = page.getByTestId('model-picker-option');
    await expect(models.nth(1)).toBeVisible();
    const names = await models.allInnerTexts();
    expect(names.join(' ')).toMatch(/Gemini/);
    expect(names.join(' ')).not.toMatch(/Claude|Opus|Sonnet/);
    await shoot(page, 'models');
    await page.keyboard.press('Escape');

    // An edit and a command wait for permission, and the checklist follows.
    await say(page, 'SCENE-WORK');
    const permission = page.locator('[data-testid="permission-card"][data-ask-state="open"]');
    await expect(permission).toBeVisible({ timeout: 30_000 });
    await shoot(page, 'permission');
    await permission.getByTestId('permission-allow').click();
    await expect(permission).toBeVisible({ timeout: 30_000 });
    await permission.getByTestId('permission-allow').click();
    await expect(transcript(page)).toContainText('All done.', { timeout: 30_000 });
    await shoot(page, 'turn');

    // A question is answered with a choice.
    await say(page, 'SCENE-QUESTION');
    const question = page.getByTestId('question-card');
    await expect(question).toContainText('Which color?', { timeout: 30_000 });
    await shoot(page, 'question');
    await question.getByText('Blue').click();
    await question.getByRole('button', { name: /^(Send|Submit|Answer)/ }).click();
    await expect(transcript(page)).toContainText('You chose 2.', { timeout: 30_000 });

    // A subagent has its own row.
    await say(page, 'SCENE-HELPER');
    await expect(transcript(page)).toContainText('The helper found them.', { timeout: 30_000 });
    await shoot(page, 'subagent');

    // A workflow shows its phases and agents, and an agent's question is asked in the chat.
    await say(page, 'SCENE-WORKFLOW');
    await expect(permission).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('working-line')).toHaveAttribute('data-waiting', 'true');
    await shoot(page, 'workflow-running');
    await permission.getByTestId('permission-allow').click();
    await expect(transcript(page)).toContainText('The survey is done.', { timeout: 30_000 });
    await page.getByRole('button', { name: /^Show \d+ completed/ }).click();
    await page.getByTestId('agent-card').filter({ hasText: 'Survey the animals' }).click();
    const run = page.getByTestId('agent-view-workflow');
    await expect(run.getByTestId('workflow-phase').first()).toContainText('Look');
    await expect(run).toContainText('lions reader');
    await shoot(page, 'workflow');
    await page.getByTestId('agent-view-close').click();

    // A plan waits for approval.
    await say(page, 'SCENE-PLAN');
    const plan = page.getByTestId('plan-card');
    await expect(plan).toContainText('Add a.txt', { timeout: 30_000 });
    await shoot(page, 'plan');
    await plan.getByText('Approve plan', { exact: true }).click();
    await plan.getByRole('button', { name: 'Continue' }).click();

    // A reached limit is said as one, with its reset time.
    await expect(page.getByTestId('send-button')).toBeVisible({ timeout: 30_000 });
    await say(page, 'SCENE-LIMIT');
    await expect(transcript(page)).toContainText(/limit/i, { timeout: 60_000 });
    await shoot(page, 'limit');

    // All of it is there after a reload.
    await page.reload();
    await expect(transcript(page)).toContainText('You approved the plan', { timeout: 60_000 });
    await expect(async () => {
      await transcript(page).evaluate((rows) => rows.scrollTo(0, 0));
      await expect(transcript(page)).toContainText('SCENE-HELLO', { timeout: 500 });
    }).toPass({ timeout: 30_000 });
  });
});

test('accounts, usage, limits and settings show it as they show the others', async ({ page }) => {
  await page.goto('/settings?section=accounts');
  const accounts = page.getByTestId('accounts-antigravity');
  await expect(accounts).toContainText('first@example.com', { timeout: 60_000 });
  await accounts.scrollIntoViewIfNeeded();
  await shoot(page, 'accounts');

  // A second account signs in beside the first.
  await page.getByTestId('account-add-antigravity').click();
  await page.getByTestId('account-new-antigravity').fill('Second');
  await page.getByTestId('account-new-confirm').click();
  const dialog = page.getByTestId('account-signin-dialog');
  await dialog.getByTestId('account-signin-has-code').click({ timeout: 30_000 });
  await shoot(page, 'sign-in');
  await dialog.getByTestId('account-signin-code').fill('code-for-second');
  await page.keyboard.press('Enter');
  const plans = dialog.getByTestId('account-signin-choice');
  await expect(plans).toHaveCount(2, { timeout: 30_000 });
  await shoot(page, 'sign-in-plan');
  await plans.first().click();
  await expect(accounts).toContainText('second@example.com', { timeout: 30_000 });
  await expect(accounts).toContainText('first@example.com');
  await shoot(page, 'accounts-two');

  for (const section of ['antigravity', 'limits', 'dependencies']) {
    await page.goto(`/settings?section=${section}`);
    await expect(page.getByTestId('settings-body').getByText('Antigravity').first()).toBeVisible({ timeout: 30_000 });
    await page.waitForLoadState('networkidle');
    await shoot(page, `settings-${section}`);
  }

  // The model and its effort are chosen from lists.
  await page.goto('/settings?section=antigravity');
  await page.getByRole('combobox', { name: 'Model', exact: true }).click();
  await page.getByRole('option', { name: /Carbon$/ }).click();
  const effort = page.getByRole('combobox', { name: 'Effort', exact: true });
  await expect(effort).toHaveText('High');
  await effort.click();
  await shoot(page, 'settings-effort');
  await page.getByRole('option', { name: 'Low' }).click();
  await expect(effort).toHaveText('Low');

  await page.setViewportSize(PHONE);
  await page.goto('/settings?section=antigravity');
  await expect(effort).toHaveText('Low');
  await page.waitForLoadState('networkidle');
  await shoot(page, 'settings-antigravity-phone');
});

test('a locked system keyring is said on the screen, and unlocked when a chat starts', async ({ page, request }) => {
  // Never this computer's own keyring: that would ask its user for a password.
  const own = ['busctl', 'secret-tool'].filter((program) => !spawnSync('which', [program], { encoding: 'utf8' }).stdout.includes('tests/fixtures/keyring/'));
  test.skip(own.length > 0, 'needs the stand-in for the system keyring first in PATH; see the comment above');
  const locked = join(FAKE, 'keyring.locked');
  const inKeyring = join(HOME, 'antigravity-unified-session');
  mkdirSync(HOME, { recursive: true });
  writeFileSync(inKeyring, '');
  // The user dismisses the prompt.
  writeFileSync(locked, '');
  try {
    await page.goto('/settings?section=accounts');
    const accounts = page.getByTestId('accounts-antigravity');
    await accounts.scrollIntoViewIfNeeded({ timeout: 60_000 });
    await expect(accounts).toContainText('The system keyring with this login is locked. Start a chat to unlock it.', { timeout: 60_000 });
    await shoot(page, 'keyring-accounts');

    await withRepository('keyring', request, async (project) => {
      await page.goto(`/project?id=${project.id}&tab=chat`);
      await page.getByTestId('new-chat').first().click();
      await page.getByTestId('new-chat-provider-antigravity').click();
      await page.getByRole('button', { name: 'Start chat' }).click();
      await page.getByTestId('permission-card').getByRole('button', { name: 'Trust and start' }).click({ timeout: 60_000 });
      await expect(transcript(page)).toContainText('The system keyring with this login is locked. Unlock it on the computer and try again.', { timeout: 30_000 });
      await shoot(page, 'keyring-refused');

      // Tried again, the user enters the password after some seconds.
      writeFileSync(locked, '6');
      await say(page, 'SCENE-HELLO');
      await expect(page.getByTestId('working-line')).toContainText('Unlock the system keyring', { timeout: 5_000 });
      await shoot(page, 'keyring-woken');
      await expect(transcript(page)).toContainText('Hello from Gemini.', { timeout: 30_000 });
      await expect(page.getByTestId('working-line')).toHaveCount(0);

      // A new chat waits as well, and can be stopped.
      writeFileSync(locked, '60');
      await page.getByTestId('new-chat-tool').click();
      await page.getByTestId('new-chat-provider-antigravity').click();
      await page.getByRole('button', { name: 'Start chat' }).click();
      await expect(page.getByTestId('working-line')).toContainText('Unlock the system keyring', { timeout: 10_000 });
      await shoot(page, 'keyring-waiting');
      await page.getByTestId('stop-button').click();
      await expect(page.getByTestId('working-line')).toHaveCount(0);
      await shoot(page, 'keyring-stopped');

      writeFileSync(locked, '0');
      await say(page, 'SCENE-QUESTION');
      const question = page.getByTestId('question-card');
      await expect(question).toContainText('Which color?', { timeout: 30_000 });
      await question.getByText('Blue').click();
      await question.getByRole('button', { name: /^(Send|Submit|Answer)/ }).click();
      await expect(transcript(page)).toContainText('You chose 2.', { timeout: 30_000 });
      // A row has Atelier's words, not the program's name for the tool.
      await expect(transcript(page)).toContainText('Asked you a question');
      await expect(transcript(page)).not.toContainText('ask_question');
      await shoot(page, 'keyring-unlocked');
    });
  } finally {
    rmSync(locked, { force: true });
    rmSync(inKeyring, { force: true });
  }
});
