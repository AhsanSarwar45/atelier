/**
 * Antigravity from the first click to a finished turn, and its place in the
 * settings: the same screens as every other provider, with what is its own.
 *
 * Its program is a stand-in that sends the messages the real one sent, so no
 * network, account or model is needed.
 *
 *   mkdir -p "$PWD/tests/.agy-fake"
 *   AGY_PATH="$PWD/server/tests/fixtures/agy/agy" AGY_FAKE_DIR="$PWD/tests/.agy-fake" \
 *     scripts/workbench-e2e.sh tests/e2e/antigravity-chat.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';

import { expect, test, type APIRequestContext, type Locator, type Page } from '@playwright/test';

const FAKE = process.env.AGY_FAKE_DIR ?? '';
/** The files that change what the stand-in answers. */
const SWITCHES = ['login.wait', 'subagents.done', 'marketplaces.off', 'marketplaces.json', 'usage.json', 'resets.json', 'claimed.json', 'credits.json'];
const drop = (name: string) => rmSync(join(FAKE, name), { force: true });
const fake = (name: string, body: unknown) => writeFileSync(join(FAKE, name), JSON.stringify(body));
/** Every local server Atelier started has ended. */
const noServerIsLeft = () => expect(() => {
  const log = join(FAKE, 'log.jsonl');
  const events = existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(Boolean).map((line) => (JSON.parse(line) as { event?: string }).event) : [];
  const count = (name: string) => events.filter((event) => event === name).length;
  expect(count('server-started')).toBeGreaterThan(0);
  expect(count('server-stopped')).toBe(count('server-started'));
}).toPass({ timeout: 20_000 });
/** Save the screen once its transitions are over. */
async function shoot(page: Page, name: string) {
  await page.waitForTimeout(500);
  await page.screenshot({ path: join(process.env.SHOTS ?? 'tests/results', `antigravity-${name}.png`) });
}
// Wide enough for the pickers to stand in the message box beside both side panels.
const DESKTOP = { width: 1600, height: 900 };
const PHONE = { width: 390, height: 844 };

// The tests share one account and one stand-in, so they run one after another.
test.describe.configure({ mode: 'default' });

test.beforeEach(async ({ page }) => {
  test.skip(!FAKE, 'needs the stand-in for Antigravity; see the comment above');
  test.setTimeout(150_000);
  SWITCHES.forEach(drop);
  fake('keyring.json', { email: 'first@example.com', plan: 'Google AI Pro' });
  // The run's own home starts signed out, so that no real keyring is asked. The stand-in has its own.
  const home = resolve(process.env.ATELIER_ANTIGRAVITY_HOME ?? '');
  expect(home.startsWith(resolve(process.env.WORKBENCH_E2E_RUN ?? 'no-run') + sep), `${home} is the run's own`).toBe(true);
  rmSync(join(home, 'antigravity-cli/cache/antigravity-keyring-unavailable'), { force: true });
  mkdirSync(join(home, 'config'), { recursive: true });
  writeFileSync(join(home, 'config/mcp_config.json'), JSON.stringify({ mcpServers: { notes: { serverUrl: 'https://notes.example.com/mcp' } } }));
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
    await say(page, 'SCENE-SUBAGENT');
    await expect(transcript(page)).toContainText('The subagent found them.', { timeout: 30_000 });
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

test('a quota used up during work is one usage limit, and the chat resumes after it', async ({ page, request }) => {
  await withRepository('quota', request, async (project) => {
    const resets = new Date(Date.now() + (93 * 60 + 53) * 1000).toISOString();
    const bucket = (id: string, window: string, left: number) => ({ id, window, remaining_fraction: left, reset_time: resets });
    fake('usage.json', { status: 'SUCCESS', command: { name: 'usage', data: { groups: [
      { name: 'Gemini Models', buckets: [bucket('gemini-weekly', 'weekly', 0.5), bucket('gemini-5h', '5h', 0)] },
    ] } } });
    expect((await request.put('/api/settings/limits', { data: { autoResume: true } })).ok()).toBe(true);
    try {
      await page.goto(`/project?id=${project.id}&tab=chat`);
      await page.getByTestId('new-chat').first().click();
      await page.getByTestId('new-chat-provider-antigravity').click();
      await page.getByRole('button', { name: 'Start chat' }).click();
      await page.getByTestId('permission-card').getByRole('button', { name: 'Trust and start' }).click({ timeout: 60_000 });
      await say(page, 'SCENE-QUOTA');
      await expect(transcript(page)).toContainText('The server is running.', { timeout: 60_000 });
      // Its background work wakes the agent, which is refused again.
      await page.waitForTimeout(20_000);
      await page.getByTestId('chat-right-rail-toggle').click();
      await page.setViewportSize(PHONE);
      await shoot(page, 'quota-phone');
      // The reset time is not cut off on a phone.
      const words = page.locator('[data-note-kind="provider/usage_limit"]').first().getByText(/resets /);
      await expect(words).toBeInViewport();
      expect(await words.evaluate((one) => one.scrollWidth - one.clientWidth)).toBeLessThanOrEqual(0);
      expect((await words.boundingBox())!.height, 'one line').toBeLessThan(24);
      await page.setViewportSize(DESKTOP);
      await shoot(page, 'quota');

      const notices = page.locator('[data-testid="note-row"][data-note-kind^="provider/"]');
      await expect(notices.first()).toContainText(/Session limit · resets /);
      await expect(page.locator('[data-testid="note-row"][data-note-kind="provider/unknown"]')).toHaveCount(0);
      await expect(page.getByTestId('assistant-message').filter({ hasText: 'quota reached' })).toHaveCount(0);
      await expect(page.getByText(/^Auto-resume at /)).toHaveCount(1, { timeout: 30_000 });
    } finally {
      await request.put('/api/settings/limits', { data: { autoResume: false } });
    }
  });
});

test('a long command takes one line of the chat, and opens', async ({ page, request }) => {
  await withRepository('long-command', request, async (project) => {
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await page.getByTestId('new-chat').first().click();
    await page.getByTestId('new-chat-provider-antigravity').click();
    await page.getByRole('button', { name: 'Start chat' }).click();
    await page.getByTestId('permission-card').getByRole('button', { name: 'Trust and start' }).click({ timeout: 60_000 });

    // On a phone the side panel would cover the chat.
    await page.getByTestId('chat-right-rail-toggle').click();
    /** On a desktop and on a phone: the card fits its chat, and is no taller than `most`. */
    const fits = async (card: Locator, most: number, name: string) => {
      for (const [size, suffix] of [[PHONE, '-phone'], [DESKTOP, '']] as const) {
        await page.setViewportSize(size);
        await card.scrollIntoViewIfNeeded();
        await expect(card).toBeVisible();
        const [box, room] = [(await card.boundingBox())!, (await transcript(page).boundingBox())!];
        expect(box.height, `${name}${suffix}: height`).toBeLessThanOrEqual(most);
        expect(box.x, `${name}${suffix}: left`).toBeGreaterThanOrEqual(room.x);
        expect(box.x + box.width, `${name}${suffix}: right`).toBeLessThanOrEqual(room.x + room.width);
        expect(await card.evaluate((one) => one.scrollWidth - one.clientWidth), `${name}${suffix}: cut off`).toBeLessThanOrEqual(0);
        await shoot(page, `long-command-${name}${suffix}`);
      }
    };

    // The whole command can be read before it is allowed.
    await say(page, 'SCENE-LONGCOMMAND');
    const asked = page.locator('[data-testid="permission-card"][data-ask-state="open"]');
    await expect(asked.getByTestId('permission-title')).toHaveText("Allow cat > note.txt <<'EOF'?", { timeout: 30_000 });
    const whole = asked.getByTestId('permission-asked-for');
    await fits(asked, 460, 'asked');
    await whole.getByText('line 170 of the note').scrollIntoViewIfNeeded();
    await expect(asked.getByTestId('permission-allow')).toBeInViewport();
    await asked.getByTestId('permission-allow').click();
    await expect(transcript(page)).toContainText('The note is saved.', { timeout: 30_000 });

    // Answered, it is one line. The keyboard opens it and closes it.
    const answered = page.locator('[data-testid="permission-card"][data-ask-state="resolved"]').last();
    await fits(answered, 60, 'answered');
    const line = answered.getByRole('button', { name: /^Allowed · cat > note\.txt/ });
    await line.focus();
    await page.keyboard.press('Enter');
    await expect(answered.getByTestId('permission-asked-for')).toContainText('line 170 of the note');
    await fits(answered, 380, 'opened');
    await line.focus();
    await page.keyboard.press('Enter');
    await expect(answered.getByTestId('permission-asked-for')).toHaveCount(0);

    // A chat from before looks the same once it is loaded again.
    await page.reload();
    await expect(transcript(page)).toContainText('The note is saved.', { timeout: 60_000 });
    await fits(answered, 60, 'reloaded');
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
  const code = dialog.getByTestId('account-signin-code');
  // A wrong code ends its sign-in, and the reason is shown. The next try has a page of its own.
  await code.fill('wrong');
  await page.keyboard.press('Enter');
  await expect(dialog.getByTestId('account-signin-reason')).toContainText('invalid_grant', { timeout: 30_000 });
  await shoot(page, 'sign-in-refused');
  await dialog.getByRole('button', { name: 'Try again' }).click();
  await dialog.getByTestId('account-signin-has-code').click({ timeout: 30_000 });
  // The code stays while it is checked.
  fake('login.wait', '');
  await code.fill('code-for-second');
  await page.keyboard.press('Enter');
  await expect(dialog.getByTestId('signing-in')).toBeVisible();
  await expect(code).toHaveValue('code-for-second');
  await shoot(page, 'sign-in-checking');
  drop('login.wait');
  const plans = dialog.getByTestId('account-signin-choice');
  await expect(plans).toHaveCount(2, { timeout: 30_000 });
  await shoot(page, 'sign-in-plan');
  await plans.first().click();
  await expect(accounts).toContainText('second@example.com', { timeout: 30_000 });
  await expect(accounts).toContainText('first@example.com');
  await shoot(page, 'accounts-two');

  for (const section of ['antigravity', 'limits', 'dependencies']) {
    await page.goto(`/settings?section=${section}`);
    await expect(page.getByTestId('settings-body').getByText(section === 'dependencies' ? 'Antigravity CLI' : 'Gemini').first()).toBeVisible({ timeout: 30_000 });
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

test('new chats start without permission requests once that mode is the default', async ({ page, request }) => {
  await withRepository('default-mode', request, async (project) => {
    const start = async () => {
      await page.getByTestId('new-chat-tool').click();
      await page.getByTestId('new-chat-provider-antigravity').click();
      await page.getByRole('button', { name: 'Start chat' }).click();
    };
    const mode = page.getByTestId('desktop-composer-settings').getByTestId('mode-picker');
    const asked = page.locator('[data-testid="permission-card"][data-ask-state="open"]');
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await start();
    await page.getByTestId('permission-card').getByRole('button', { name: 'Trust and start' }).click({ timeout: 60_000 });
    await say(page, 'SCENE-HELLO');
    await expect(transcript(page)).toContainText('Hello from Gemini.', { timeout: 60_000 });

    // The star in the menu of the chat.
    await mode.click();
    const star = page.getByTestId('mode-picker-default-skip-permissions');
    await star.click();
    await shoot(page, 'default-mode');
    await expect(star).toHaveAttribute('data-default', 'true');
    await expect(page.getByText(/Choose this mode in the chat instead/)).toHaveCount(0);
    await page.keyboard.press('Escape');

    // This chat keeps its mode, and still asks.
    await expect(mode).toHaveText('Default');
    await say(page, 'SCENE-TWOCOMMANDS');
    await expect(asked).toBeVisible({ timeout: 30_000 });
    const before = page.url();

    // The next one starts in the default mode, and asks for nothing.
    await start();
    await expect(page).not.toHaveURL(before);
    await expect(mode).toHaveText('Skip permissions', { timeout: 60_000 });
    await say(page, 'SCENE-TWOCOMMANDS');
    await expect(transcript(page)).toContainText('Two commands ran.', { timeout: 60_000 });
    await expect(page.getByTestId('permission-card')).toHaveCount(0);
    await shoot(page, 'default-mode-new-chat');

    // The settings show the same default, and change it.
    await page.goto('/settings?section=antigravity&tab=permissions');
    const starting = page.getByRole('combobox', { name: 'Starting mode', exact: true });
    const confirmation = page.getByRole('combobox', { name: 'Tool confirmation', exact: true });
    await expect(starting).toContainText('Skip permissions', { timeout: 30_000 });
    await expect(confirmation).toHaveText('Provider default');
    await starting.click();
    await shoot(page, 'settings-starting-mode');
    await page.getByRole('option', { name: 'Accept edits' }).click();
    await expect(starting).toContainText('Accept edits');
    // A setting for every chat of the account changes the mode that is shown, and back.
    await confirmation.click();
    await page.getByRole('option', { name: 'Only when a rule says so' }).click();
    await expect(starting).toContainText('Skip permissions');
    await starting.click();
    await page.getByRole('option', { name: 'Plan', exact: false }).click();
    await expect(starting).toContainText('Plan');
    await expect(confirmation).toHaveText('Provider default');

    // On a phone.
    await page.setViewportSize(PHONE);
    await page.reload();
    await expect(starting).toContainText('Plan', { timeout: 30_000 });
    await starting.click();
    await shoot(page, 'settings-starting-mode-phone');
    await page.getByRole('option', { name: 'Skip permissions' }).click();
    await expect(starting).toContainText('Skip permissions');
    await page.goto(before);
    await page.getByTestId('mobile-composer-settings').click({ timeout: 60_000 });
    await page.getByTestId('mobile-mode-picker').click();
    await expect(page.getByTestId('mobile-mode-picker-default-skip-permissions')).toHaveAttribute('data-default', 'true');
    await page.getByTestId('mobile-mode-picker-default-default').click();
    await expect(page.getByTestId('mobile-mode-picker-default-default')).toHaveAttribute('data-default', 'true');
    await page.getByTestId('mobile-mode-picker-default-skip-permissions').click();
    await expect(page.getByTestId('mobile-mode-picker-default-skip-permissions')).toHaveAttribute('data-default', 'true');
    await shoot(page, 'default-mode-phone');
    // The other tests start in the first mode.
    await page.getByTestId('mobile-mode-picker-default-default').click();
    await expect(page.getByTestId('mobile-mode-picker-default-default')).toHaveAttribute('data-default', 'true');
  });
  await noServerIsLeft();
});

test('one subagent is stopped, and the chat shows its context window and the usage', async ({ page, request }) => {
  const day = 24 * 60 * 60 * 1000;
  const reset = (days: number) => new Date(Date.now() + days * day).toISOString();
  fake('usage.json', { status: 'SUCCESS', command: { name: 'usage', data: { groups: [{ name: 'Gemini Models', buckets: [
    { id: 'gemini-weekly', window: 'weekly', remaining_fraction: 0.41, reset_time: reset(4) },
    { id: 'gemini-5h', window: '5h', remaining_fraction: 0.08, reset_time: reset(0.1) }] }] } } });
  fake('resets.json', [
    { resetId: 'r-full', displayLabel: 'Full reset', expireTime: reset(20), claimable: true, remainingCount: 1, bucketIds: ['gemini-weekly', 'gemini-5h'] },
    { resetId: 'r-week', displayLabel: 'Weekly reset', claimable: false, remainingCount: 1, bucketIds: ['gemini-weekly'], ineligibleReason: 'QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD' }]);
  fake('credits.json', [{ creditType: 'GOOGLE_ONE_AI', creditAmount: '1234' }]);
  await withRepository('controls', request, async (project) => {
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await page.getByTestId('new-chat').first().click();
    await page.getByTestId('new-chat-provider-antigravity').click();
    await page.getByRole('button', { name: 'Start chat' }).click();
    await page.getByTestId('permission-card').getByRole('button', { name: 'Trust and start' }).click({ timeout: 60_000 });

    // The first is stopped, and the second goes on.
    await say(page, 'SCENE-SUBAGENTS');
    const working = page.locator('[data-testid="subagent-row"][data-state="running"]');
    await expect(working).toHaveCount(2, { timeout: 60_000 });
    await working.first().getByTestId('subagent-stop').click();
    await expect(working).toHaveCount(1, { timeout: 30_000 });
    await shoot(page, 'subagent-stopped');
    await expect(page.getByTestId('send-button')).toHaveCount(0);
    writeFileSync(join(FAKE, 'subagents.done'), '');
    await expect(transcript(page)).toContainText('A subagent found them.', { timeout: 30_000 });

    await page.getByTestId('context-chip-open').click();
    await expect(page.getByTestId('token-piece').first()).toBeVisible({ timeout: 30_000 });
    await shoot(page, 'context');
    await page.keyboard.press('Escape');

    // A saved reset is used, after a confirmation.
    await page.getByTestId('plan-chip').first().click();
    const resets = page.getByTestId('usage-reset');
    await expect(resets).toHaveCount(2, { timeout: 30_000 });
    await expect(page.getByTestId('usage-credits')).toContainText('1,234');
    await expect(page.getByTestId('usage-driving').first()).toBeVisible();
    await shoot(page, 'usage');
    await page.setViewportSize(PHONE);
    await shoot(page, 'usage-phone');
    await page.setViewportSize(DESKTOP);
    await resets.first().getByTestId('usage-reset-use').click();
    await page.getByTestId('usage-reset-confirm').click();
    await expect(page.getByTestId('usage-reset-outcome')).toBeVisible({ timeout: 30_000 });
    await shoot(page, 'usage-reset');
  });
  await noServerIsLeft();
});

test('an MCP server is signed in to and out of', async ({ page }) => {
  await page.goto('/settings?section=antigravity&tab=connectors');
  // Its CLI does not say that a server needs a sign-in, so signing in and out is on the page of the server.
  await page.getByTestId('mcp-open-notes').click({ timeout: 60_000 });
  const about = page.getByTestId('mcp-dialog');
  const signIn = about.getByTestId('mcp-page-login-notes');
  await signIn.click();
  const dialog = page.getByTestId('mcp-signin-dialog');
  await expect(dialog.getByTestId('account-signin-url')).toHaveAttribute('data-url', /^https:\/\/sign-in\.example\//, { timeout: 30_000 });
  const code = dialog.getByTestId('account-signin-code');
  await code.fill('wrong');
  await page.keyboard.press('Enter');
  await expect(dialog.getByTestId('account-signin-refused')).toBeVisible({ timeout: 30_000 });
  await expect(code).toHaveValue('wrong');
  await shoot(page, 'mcp-refused');
  fake('login.wait', '');
  await code.fill('code-for-mcp');
  await page.keyboard.press('Enter');
  await expect(dialog.getByTestId('signing-in')).toBeVisible();
  await expect(code).toHaveValue('code-for-mcp');
  await page.setViewportSize(PHONE);
  await shoot(page, 'mcp-sign-in-phone');
  await page.setViewportSize(DESKTOP);
  drop('login.wait');
  await expect(dialog).toBeHidden({ timeout: 30_000 });
  await expect(page.getByTestId('mcp-server-notes').getByTestId('mcp-auth-notes')).toHaveText('Signed in');
  await shoot(page, 'mcp-signed-in');
  await about.getByTestId('mcp-page-logout-notes').click();

  // Escape closes the sign-in alone.
  await signIn.click({ timeout: 30_000 });
  await expect(dialog.getByTestId('account-signin-url')).toBeVisible({ timeout: 30_000 });
  await shoot(page, 'mcp-dialog-over-page');
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(about).toBeVisible();
  await noServerIsLeft();
});

test('a marketplace is added, installed from and removed, where Google allows it', async ({ page }) => {
  fake('marketplaces.json', { 'me/market': { displayName: 'my-market', plugins: [{ name: 'hello', description: 'Says hello' }] } });
  await page.goto('/settings?section=antigravity&tab=plugins');
  await page.getByTestId('marketplace-add').click({ timeout: 60_000 });
  await page.getByTestId('marketplace-add-input').fill('me/none');
  await page.keyboard.press('Enter');
  await expect(page.getByText(/Repository not found/).first()).toBeVisible({ timeout: 30_000 });
  await shoot(page, 'marketplace-not-found');
  await page.reload();
  await page.getByTestId('marketplace-add').click({ timeout: 60_000 });
  await page.getByTestId('marketplace-add-input').fill('me/market');
  await page.keyboard.press('Enter');
  const added = page.getByTestId('extension-marketplaces-custom-me-market');
  await expect(added).toContainText('my-market', { timeout: 30_000 });
  await shoot(page, 'marketplace-added');

  await page.getByTestId('plugin-browse').click();
  await page.getByTestId('plugin-catalogue-search').fill('hello');
  await page.getByTestId('plugin-catalogue-install-hello@custom-me-market').click({ timeout: 30_000 });
  await expect(page.getByTestId('extension-plugins-hello')).toContainText('my-market', { timeout: 30_000 });
  await shoot(page, 'marketplace-installed');
  await page.keyboard.press('Escape');
  await page.setViewportSize(PHONE);
  await added.scrollIntoViewIfNeeded();
  await shoot(page, 'marketplaces-phone');
  await page.setViewportSize(DESKTOP);
  await page.getByTestId('extension-remove-custom-me-market').click();
  await expect(added).toBeHidden({ timeout: 30_000 });
  await noServerIsLeft();
});
