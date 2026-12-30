/**
 * DeepSeek from the first click to an empty balance, and its place in the
 * settings: the same screens as every other provider, with what is its own.
 *
 * Its program is the official one, downloaded by the app. DeepSeek's servers
 * are a stand-in (server/tests/it/deepseek_service.rs), so no account is needed.
 * Name a free port for it:
 *
 *   ATELIER_DEEPSEEK_SERVER=http://127.0.0.1:<port> scripts/workbench-e2e.sh tests/e2e/deepseek-chat.spec.ts
 */
import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const SERVER = process.env.ATELIER_DEEPSEEK_SERVER ?? '';
const HOME = resolve(process.env.DSH_HOME ?? '');
const FIRST = 'sk-first-0123456789abcdef';
const SECOND = 'sk-second-0123456789fedcba';
// Wide enough for the pickers to stand in the message box beside both side panels.
const DESKTOP = { width: 1600, height: 900 };
const PHONE = { width: 390, height: 844 };

// Every case has the one stand-in and the one account of the computer.
test.describe.configure({ mode: 'serial' });

let standIn: ChildProcess;
let said = '';

/** One line to the stand-in, once it has done it. */
async function tell(line: string) {
  said = '';
  standIn.stdin!.write(`${line}\n`);
  await expect.poll(() => said, { timeout: 10_000 }).toContain('done');
}

test.beforeAll(async () => {
  test.skip(!SERVER, 'needs an address for the stand-in; see the comment above');
  test.setTimeout(150_000);
  standIn = spawn('cargo', ['test', '-q', '--manifest-path', 'server/Cargo.toml', '--test', 'it', 'deepseek_browser::', '--', '--ignored', '--nocapture'], {
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  standIn.stdout!.on('data', (words: Buffer) => { said += words.toString(); });
  await expect.poll(() => said, { timeout: 140_000 }).toContain('serving');
});

test.afterAll(async () => {
  if (!standIn) return;
  const ended = new Promise((resolve) => standIn.once('exit', resolve));
  standIn.stdin!.end();
  await ended;
});

/** The computer's own account is signed in with this key, or signed out. */
function computerHas(key: string | null) {
  expect(HOME.startsWith(resolve(process.env.WORKBENCH_E2E_RUN ?? 'no-run') + sep), `${HOME} is the run's own`).toBe(true);
  const file = join(HOME, '.credentials.yaml');
  if (key) writeFileSync(file, `version: 1\nrefs:\n  DEEPSEEK_API_KEY: ${key}\n`, { mode: 0o600 });
  else rmSync(file, { force: true });
}

/** Save the screen once its transitions are over. */
async function shoot(page: Page, name: string) {
  await page.waitForTimeout(500);
  await page.screenshot({ path: join(process.env.SHOTS ?? 'tests/results', `deepseek-${name}.png`) });
}

test.beforeEach(async ({ page }) => {
  test.setTimeout(150_000);
  await page.setViewportSize(DESKTOP);
  // This build and this computer's own provider CLIs may be out of date, and those notices cover buttons.
  await page.route(/\/api\/version\/check/, (route) => route.abort());
  await page.route(/\/api\/providers\/updates/, (route) => route.fulfill({ json: [] }));
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

async function withRepository(name: string, request: APIRequestContext, run: (project: { id: string; path: string }) => Promise<void>) {
  const root = join(__dirname, '..', `.workbench-run-deepseek-${name}`);
  rmSync(root, { recursive: true, force: true });
  mkdirSync(root, { recursive: true });
  writeFileSync(join(root, 'notes.txt'), 'one\n');
  execFileSync('git', ['init', '-q', '-b', 'main', root]);
  const made = await request.post('/api/projects', { data: { name: `deepseek ${name}`, path: root, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string; path: string };
  try {
    await run(project);
  } finally {
    await request.delete(`/api/projects/${project.id}`);
    rmSync(root, { recursive: true, force: true });
  }
}

async function openChat(page: Page, project: { id: string }, shot?: string) {
  await page.goto(`/project?id=${project.id}&tab=chat`);
  await page.getByTestId('new-chat').first().click();
  await page.getByTestId('new-chat-provider-deepseek').click();
  await page.mouse.move(0, 0);
  if (shot) await shoot(page, shot);
  await page.getByRole('button', { name: 'Start chat' }).click();
}

async function say(page: Page, text: string) {
  await page.getByTestId('composer-frame').locator('.cm-content').click();
  await page.keyboard.type(text);
  await page.getByTestId('send-button').click();
}

const transcript = (page: Page) => page.getByTestId('transcript');

/** Save the chat as a phone shows it, without the panel beside it. */
async function shootOnPhone(page: Page, name: string, shows = async () => {}) {
  await page.setViewportSize(PHONE);
  const details = page.getByRole('button', { name: 'Hide chat details' });
  const open = await details.isVisible();
  if (open) await details.click();
  await shows();
  await shoot(page, name);
  expect(await page.evaluate(() => document.documentElement.scrollWidth), 'nothing is wider than the phone').toBeLessThanOrEqual(PHONE.width);
  await page.setViewportSize(DESKTOP);
  if (open) await page.getByRole('button', { name: 'Show chat details' }).click();
}

test('the first chat downloads the program and signs in with a key', async ({ page, request }) => {
  computerHas(null);
  await tell('download half');
  // Before the download there are no models to choose from.
  const settings = page.getByTestId('settings-body');
  await page.goto('/settings?section=default-agents');
  await settings.getByRole('combobox', { name: 'New chat provider' }).click();
  await page.getByRole('option', { name: 'DeepSeek' }).click();
  await expect(settings).toContainText('DeepSeek Harness is not downloaded yet.', { timeout: 30_000 });
  await shoot(page, 'settings-not-downloaded');
  await page.setViewportSize(PHONE);
  await shoot(page, 'settings-not-downloaded-phone');
  await page.setViewportSize(DESKTOP);
  await withRepository('first', request, async (project) => {
    await openChat(page, project, 'new-chat');
    const working = page.getByTestId('working-line');
    await expect(working).toContainText(/Downloading DeepSeek Harness.*50 of 101 MB/, { timeout: 30_000 });
    // What is written meanwhile waits for the program.
    await say(page, 'hello');
    await expect(working).toContainText(/Downloading DeepSeek Harness.*50 of 101 MB/);
    await shoot(page, 'download');
    await shootOnPhone(page, 'download-phone');
    await tell('download all');
    const signIn = page.getByTestId('chat-signin-button');
    await expect(signIn).toBeVisible({ timeout: 90_000 });
    await shoot(page, 'signed-out');

    await signIn.click();
    const dialog = page.getByTestId('account-signin-dialog');
    await expect(dialog.getByTestId('account-signin-choice')).toHaveCount(2, { timeout: 30_000 });
    await shoot(page, 'sign-in');
    await dialog.getByRole('button', { name: /API key/ }).click();
    const key = dialog.getByLabel('API key');
    await expect(key).toHaveAttribute('type', 'password');
    await expect(dialog.getByRole('link', { name: 'Create an API key' })).toHaveAttribute('href', /^https:\/\/platform\.deepseek\.com\//);
    await expect(dialog).not.toContainText('Starting…');
    await shoot(page, 'sign-in-key');
    // A refused key is entered again.
    await key.fill('sk-wrong');
    await page.keyboard.press('Enter');
    await expect(dialog.getByTestId('account-signin-refused')).toBeVisible({ timeout: 30_000 });
    await expect(key).toHaveValue('');
    await shoot(page, 'sign-in-refused');
    await page.setViewportSize(PHONE);
    await shoot(page, 'sign-in-refused-phone');
    await page.setViewportSize(DESKTOP);
    await key.fill(FIRST);
    await page.keyboard.press('Enter');
    await expect(dialog.getByTestId('account-signin-state')).toContainText('Signed in with API key ending in cdef.', { timeout: 30_000 });
    expect(readFileSync(join(HOME, '.credentials.yaml'), 'utf8')).toContain(FIRST);
    await shoot(page, 'sign-in-done');
    await dialog.getByRole('button', { name: 'Done' }).click();
    await shoot(page, 'after-sign-in');

    await expect(transcript(page)).toContainText('Hello from DeepSeek.', { timeout: 60_000 });
    await shoot(page, 'signed-in');
  });
});

test('a chat works, asks, plans and stops when the balance is used up', async ({ page, request }) => {
  computerHas(FIRST);
  await tell(`balance ${FIRST} 12.50`);
  await withRepository('chat', request, async (project) => {
    await openChat(page, project);
    await say(page, 'hello');
    await expect(transcript(page)).toContainText('Hello from DeepSeek.', { timeout: 60_000 });
    await page.getByTestId('model-picker').click();
    await expect(page.getByTestId('model-picker-option')).toHaveCount(2);
    await shoot(page, 'models');
    await page.keyboard.press('Escape');

    // Inside the project nothing asks, and the checklist follows.
    await say(page, 'SCENE-WORK');
    await expect(transcript(page)).toContainText('All done.', { timeout: 60_000 });
    expect(readFileSync(join(project.path, 'hello.txt'), 'utf8')).toBe('hi\n');
    await shoot(page, 'turn');

    // A command that has to leave the sandbox asks, with its reason.
    const outside = join(__dirname, '..', '.workbench-run-deepseek-outside.txt');
    rmSync(outside, { force: true });
    await say(page, `SCENE-ESCALATE ${outside}`);
    const permission = page.locator('[data-testid="permission-card"][data-ask-state="open"]');
    await expect(permission).toContainText('The file is outside the project.', { timeout: 30_000 });
    // Pinned, the request can be read beside its answers.
    const pin = page.getByTestId('waiting-line').filter({ hasText: 'The file is outside the project.' });
    const [words, row] = await pin.getByTestId('pin-actions').evaluate((answers) => [
      (answers.previousElementSibling as HTMLElement).offsetWidth, (answers.parentElement as HTMLElement).offsetWidth]);
    expect(words, `${words} of ${row} px`).toBeGreaterThan(row * 0.3);
    // Every answer is a button of one line, however long the command is.
    const answersFit = async (where: string) => {
      for (const [card, place] of [[permission, 'card'], [pin, 'pin']] as const) {
        const sizes = await card.locator('[data-ask-kind]').evaluateAll((all) =>
          all.map((one) => ({ says: one.textContent, height: one.clientHeight, width: one.clientWidth })));
        expect(sizes.map((one) => one.says), `${place}, ${where}`).toEqual(['Allow once', 'Always allow this command', 'Reject']);
        for (const one of sizes) expect(one.height <= 40 && one.width <= 240, `${place}, ${where}: ${JSON.stringify(one)}`).toBe(true);
      }
    };
    await answersFit('desktop');
    await shoot(page, 'permission');
    await permission.locator('[data-ask-kind="allow_always"]').hover();
    await expect(page.getByRole('tooltip')).toContainText('In this project, with full access');
    await shoot(page, 'permission-tooltip');
    await page.mouse.move(0, 0);
    await page.setViewportSize(PHONE);
    await answersFit('phone');
    await shootOnPhone(page, 'permission-phone');
    await permission.getByTestId('permission-allow').click();
    await expect(transcript(page)).toContainText('I tried.', { timeout: 30_000 });
    expect(readFileSync(outside, 'utf8')).toBe('out\n');
    rmSync(outside);

    await say(page, 'SCENE-QUESTION');
    const question = page.getByTestId('question-card');
    await expect(question).toContainText('Which color?', { timeout: 30_000 });
    await shoot(page, 'question');
    await question.getByText('Blue').click();
    await question.getByRole('button', { name: /^(Send|Submit|Answer)/ }).click();
    await expect(transcript(page)).toContainText('You chose Blue.', { timeout: 30_000 });

    // A subagent has its own row, and a workflow shows its phases.
    await say(page, 'SCENE-HELPER CHILD');
    await expect(transcript(page)).toContainText('The helper is done.', { timeout: 60_000 });
    await shoot(page, 'subagent');
    await say(page, 'SCENE-WORKFLOW');
    await expect(transcript(page)).toContainText('The survey is done.', { timeout: 60_000 });
    await page.getByRole('button', { name: /^Show \d+ completed/ }).click();
    await page.getByTestId('agent-card').filter({ hasText: 'survey' }).first().click();
    const run = page.getByTestId('agent-view-workflow');
    await expect(run.getByTestId('workflow-phase').first()).toContainText('Look', { timeout: 30_000 });
    await expect(run).toContainText('DeepSeek-V4.1-Flash');
    await shoot(page, 'workflow');
    // What an agent of it did is read by opening it.
    await run.locator('[data-testid^="workflow-agent-open-"]').first().click();
    const agent = page.getByTestId('agent-view-said');
    await expect(agent).toContainText('The notes say one.', { timeout: 30_000 });
    await expect(agent).toContainText('notes.txt');
    await shoot(page, 'workflow-agent');
    await page.getByTestId('agent-view-close').click();

    await page.getByTestId('context-chip-open').click();
    await expect(page.getByTestId('token-piece').first()).toBeVisible({ timeout: 30_000 });
    await shoot(page, 'context');
    await page.keyboard.press('Escape');

    // The balance stands where another account has its limits.
    const chip = page.getByTestId('plan-chip');
    await expect(chip).toHaveText('$12.50', { timeout: 30_000 });
    await chip.click();
    await expect(page.getByTestId('usage-balance')).toContainText('$12.50');
    await expect(page.getByTestId('usage-view')).not.toContainText('Plan usage');
    await expect(page.getByRole('link', { name: 'Top up' })).toHaveAttribute('href', 'https://platform.deepseek.com/top_up');
    await shoot(page, 'usage');
    await page.setViewportSize(PHONE);
    await shoot(page, 'usage-phone');
    await page.setViewportSize(DESKTOP);
    await page.getByTestId('usage-close').click();

    // An empty balance says so, with the page to top it up.
    await tell(`balance ${FIRST} 0.00`);
    await say(page, 'hello again');
    const topUp = transcript(page).getByRole('link', { name: /Top up/ });
    await expect(topUp).toHaveAttribute('href', /^https:\/\/platform\.deepseek\.com\//, { timeout: 60_000 });
    await expect(transcript(page)).toContainText('Insufficient balance');
    await expect(chip).toHaveText('$0.00', { timeout: 60_000 });
    await shoot(page, 'no-balance');
    await shootOnPhone(page, 'no-balance-phone');

    // It goes on once there is money, and the link is gone.
    await tell(`balance ${FIRST} 20.00`);
    await say(page, 'SCENE-HELLO and once more');
    await expect(transcript(page).getByText('Hello from DeepSeek.').last()).toBeInViewport({ timeout: 60_000 });
    await expect(topUp).toHaveCount(0);

    // All of it is there after a reload.
    await page.reload();
    await expect(transcript(page)).toContainText('and once more', { timeout: 60_000 });
    await expect(async () => {
      await transcript(page).evaluate((rows) => rows.scrollTo(0, 0));
      await expect(transcript(page)).toContainText('SCENE-WORK', { timeout: 500 });
    }).toPass({ timeout: 30_000 });
    await shoot(page, 'reopened');
  });
});

test('a plan waits for approval, and a turn is stopped', async ({ page, request }) => {
  computerHas(FIRST);
  await withRepository('plan', request, async (project) => {
    await openChat(page, project);
    await say(page, 'hello');
    await expect(transcript(page)).toContainText('Hello from DeepSeek.', { timeout: 60_000 });
    await page.getByTestId('mode-picker').click();
    await shoot(page, 'modes');
    await page.getByTestId('mode-picker-option').filter({ hasText: 'Plan' }).click();
    await say(page, 'SCENE-PLAN');
    const plan = page.getByTestId('plan-card');
    await expect(plan).toContainText('Add a.txt', { timeout: 30_000 });
    await expect(page.getByTestId('working-line')).toContainText('Needs input', { timeout: 10_000 });
    await shoot(page, 'plan');
    await plan.getByText('Approve plan', { exact: true }).click();
    await plan.getByRole('button', { name: 'Continue' }).click();
    await expect(transcript(page)).toContainText('The plan is carried out.', { timeout: 60_000 });
    expect(readFileSync(join(project.path, 'a.txt'), 'utf8')).toBe('a\n');

    await say(page, 'SCENE-WAIT');
    await expect(transcript(page)).toContainText('tick', { timeout: 30_000 });
    await page.getByTestId('stop-button').click();
    await expect(page.getByTestId('send-button')).toBeVisible({ timeout: 30_000 });
    await shoot(page, 'stopped');
  });
});

test('what the agent does by itself is seen', async ({ page, request }) => {
  computerHas(FIRST);
  await tell(`balance ${FIRST} 12.50`);
  await withRepository('alone', request, async (project) => {
    await openChat(page, project);
    // A busy service is asked again.
    await tell('fail 3 503');
    await say(page, 'hello');
    await expect(page.getByTestId('working-line')).toContainText('Retrying', { timeout: 60_000 });
    await shoot(page, 'retrying');
    await expect(transcript(page)).toContainText('Hello from DeepSeek.', { timeout: 60_000 });

    // A command left running shows what it prints, and how it ended.
    await say(page, 'SCENE-LEAVE echo $((5 * 5)); sleep 12; echo $((6 * 7)); exit 3');
    await expect(transcript(page)).toContainText('It runs on.', { timeout: 30_000 });
    const row = page.getByTestId('agent-card').filter({ hasText: 'Leave it running' }).first();
    await row.click();
    const view = page.getByTestId('agent-view');
    await expect(view).toContainText('25', { timeout: 10_000 });
    await expect(view).not.toContainText('42');
    await shoot(page, 'left-running');
    await expect(view).toContainText('42', { timeout: 30_000 });
    await expect(view).toContainText(/exit(ed| code)?:? ?(with )?3/i);
    await shoot(page, 'left-running-ended');
    await page.getByTestId('agent-view-close').click();
    await expect(transcript(page)).toContainText('It has ended.', { timeout: 30_000 });

    // The agent works on towards a goal of its own.
    await say(page, 'SCENE-GOAL');
    await expect(transcript(page)).toContainText('Goal set: SCENE-ROUND of the notes', { timeout: 30_000 });
    await expect(transcript(page)).toContainText('Goal blocked: Goal reached its configured limit of 1 rounds.', { timeout: 30_000 });
    await shoot(page, 'goal');
    await shootOnPhone(page, 'goal-phone');
  });
});

test('accounts and settings show it as they show the others', async ({ page, context }) => {
  computerHas(FIRST);
  await page.goto('/settings?section=accounts');
  const accounts = page.getByTestId('accounts-deepseek');
  await expect(accounts).toContainText('ending in cdef', { timeout: 60_000 });
  await accounts.scrollIntoViewIfNeeded();
  await shoot(page, 'accounts');
  await shootOnPhone(page, 'accounts-phone', async () => {
    const line = page.getByTestId('account-standing-deepseek-system');
    await expect(line).toHaveText('Signed in with API key ending in cdef');
    // The page keeps its desktop menu for a frame after the window narrows.
    await expect.poll(() => line.evaluate((shown) => shown.clientWidth), { message: 'the phone layout is drawn' }).toBeGreaterThan(100);
    expect(await line.evaluate((shown) => shown.scrollWidth <= shown.clientWidth), 'the line is not cut off').toBe(true);
  });

  // A second account signs in with a key of its own.
  const add = async (name: string, way: RegExp) => {
    await page.getByTestId('account-add-deepseek').click();
    await page.getByTestId('account-new-deepseek').fill(name);
    await page.getByTestId('account-new-confirm').click();
    await page.getByTestId('account-signin-dialog').getByRole('button', { name: way }).click({ timeout: 30_000 });
  };
  const dialog = page.getByTestId('account-signin-dialog');
  await add('Second', /API key/);
  await dialog.getByLabel('API key').fill(SECOND);
  await page.keyboard.press('Enter');
  await expect(accounts).toContainText('ending in dcba', { timeout: 30_000 });
  await page.keyboard.press('Escape');

  // A third in the browser.
  await add('Third', /DeepSeek account/);
  const link = dialog.getByTestId('account-signin-url');
  await expect(link).toBeVisible({ timeout: 30_000 });
  await shoot(page, 'sign-in-browser');
  const platform = await context.newPage();
  await platform.goto((await link.getAttribute('data-url'))!);
  await expect(platform.locator('body')).toContainText('You can close this page.');
  await platform.close();
  await expect(accounts).toContainText('b***@example.com', { timeout: 30_000 });
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await shoot(page, 'accounts-three');

  const settings = page.getByTestId('settings-body');
  await page.goto('/settings?section=default-agents');
  await settings.getByRole('combobox', { name: 'New chat provider' }).click();
  await page.getByRole('option', { name: 'DeepSeek' }).click();
  await expect(settings.getByRole('combobox', { name: /^New chat (model|effort)/ })).toHaveCount(2, { timeout: 30_000 });
  await shoot(page, 'settings-default-agents');
  // There is no limit to stop it at.
  await page.goto('/settings?section=limits');
  await expect(settings.getByText('ChatGPT').first()).toBeVisible({ timeout: 30_000 });
  await expect(settings).not.toContainText('DeepSeek');
  await page.setViewportSize(PHONE);
  await page.goto('/settings?section=default-agents');
  await expect(settings.getByRole('combobox', { name: 'New chat provider' })).toContainText('DeepSeek', { timeout: 30_000 });
  await shoot(page, 'settings-default-agents-phone');
});

test('its settings page has its defaults, the commands it always allows and its MCP servers', async ({ page }) => {
  computerHas(FIRST);
  const file = join(HOME, 'atelier/settings.json');
  const saved = () => (existsSync(file) ? (JSON.parse(readFileSync(file, 'utf8')) as Record<string, unknown>) : {});
  await page.goto('/settings?section=deepseek');
  await expect(page.getByTestId('settings-section-claude')).toBeVisible({ timeout: 60_000 });
  await shoot(page, 'settings-page');
  const section = page.getByTestId('provider-section-deepseek');
  await section.locator('#setting-deepseek-permission').click();
  await page.getByRole('option', { name: 'Full access' }).click();
  await expect.poll(saved).toMatchObject({ permission: 'danger-full-access' });
  await section.locator('#setting-deepseek-permission').click();
  await page.getByRole('option', { name: 'Read only' }).click();
  await expect.poll(saved).toMatchObject({ permission: 'read-only' });

  await section.getByRole('tab', { name: 'Permissions' }).click();
  await section.locator('#setting-deepseek-allow-workspace-write').fill('/work: cargo test');
  await section.locator('#setting-deepseek-allow-workspace-write').blur();
  await expect.poll(saved).toMatchObject({ allow: { 'workspace-write': ['/work: cargo test'] } });
  await shoot(page, 'settings-page-permissions');

  await section.getByRole('tab', { name: 'MCP servers' }).click();
  await section.getByTestId('mcp-add').click();
  await page.getByTestId('mcp-add-id').fill('notes');
  await page.getByTestId('mcp-add-command').fill('python3 notes.py');
  await page.getByTestId('mcp-add-submit').click();
  await expect(section.getByTestId('mcp-server-notes')).toBeVisible();
  await shoot(page, 'settings-page-servers');
  await page.setViewportSize(PHONE);
  await shoot(page, 'settings-page-servers-phone');
  expect(await page.evaluate(() => document.documentElement.scrollWidth), 'nothing is wider than the phone').toBeLessThanOrEqual(PHONE.width);
});
