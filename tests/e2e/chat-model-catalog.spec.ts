import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { expect, test, type APIRequestContext } from '@playwright/test';

import { restartInstance } from './restart';

/**
 * The model menu is the active provider's advertised catalog. Atelier does not
 * carry a second release list or provider runtime that can become stale or
 * offer a model the user's installed provider cannot actually select.
 *
 * The unit cases under src/workbench/__tests__ and workbench/src/__tests__
 * prove the merge and the markup on their own. This one proves the two ends are
 * joined through the real server, the real sidecar and a real agent — that what
 * the install knows is what the user is offered, and that the screenshot the job
 * is signed off on is a screenshot of the running app.
 *
 * Run with the hermetic adapters and installed-provider stand-ins:
 * BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 * CLAUDE_PATH="$PWD/tests/fixtures/acp-adapters/claude" \
 * CODEX_PATH="$PWD/tests/fixtures/acp-adapters/codex" \
 * scripts/workbench-e2e.sh tests/e2e/chat-model-catalog.spec.ts
 */

/** Where a run leaves its proof. */
const SHOTS = 'tests/results';

/** Starting an agent is a process launch. */
const HELLO_MS = 120_000;

/** A folder of its own, so this case never runs an agent in someone's work. */
const FIXTURE = join(__dirname, '..', '.workbench-run-model-catalog');

/** The width this is looked at, with both columns open. */
const SCREEN = { width: 1440, height: 1000 };
const PROVIDERS = ['claude', 'codex'] as const;
const BINARY = process.env.ATELIER_BINARY ?? join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

function installProviderCatalog(provider: typeof PROVIDERS[number], models: string[]) {
  writeFileSync(join(process.env.WORKBENCH_E2E_RUN!, `${provider}-models.json`), JSON.stringify(models));
}

/**
 * A project of this run's own, marked as a test project so it stays off the
 * owner's dashboard and is swept up rather than living on their machine.
 */
async function fixtureProject(request: APIRequestContext): Promise<{ id: string; path: string }> {
  const listed = (await (await request.get('/api/projects?include_test=true')).json()) as {
    id: string;
    path: string;
  }[];
  const found = listed.find((p) => p.path === FIXTURE);
  if (found) return found;
  const made = await request.post('/api/projects', {
    data: { name: 'workbench-model-catalog', path: FIXTURE, isTest: true },
  });
  expect(made.status(), await made.text()).toBe(201);
  return (await made.json()) as { id: string; path: string };
}

test.describe('the model menu', () => {
  test.use({ viewport: SCREEN });
  test.describe.configure({ timeout: 300_000, mode: 'serial' });

  test.beforeAll(() => {
    mkdirSync(SHOTS, { recursive: true });
    rmSync(FIXTURE, { recursive: true, force: true });
    mkdirSync(join(FIXTURE, '.claude'), { recursive: true });
  });

  /**
   * A test project is left off the plain list, which is the list the project
   * page itself reads — so this page asks for them too, and a real visitor
   * typing the same address still sees none.
   */
  test.beforeEach(async ({ page }) => {
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
  });

  for (const provider of PROVIDERS) test(`${provider} draws exactly its active provider catalog and can select one of its models`, async ({
    page, request,
  }) => {
    installProviderCatalog(provider, [`${provider}-installed-old`, `${provider}-installed-other`]);
    const project = await fixtureProject(request);
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await page.getByTestId('new-chat-tool').click();
    // Nobody has said which agent this project uses, so it asks. The catalog
    // must come from the selected agent rather than a shared release list.
    const asking = page.getByTestId('new-chat-provider-dialog');
    await asking.waitFor({ timeout: HELLO_MS });
    await page.getByTestId(`new-chat-provider-${provider}`).click();
    await asking.getByRole('button', { name: 'Start chat' }).click();
    await page.waitForURL((url) => Boolean(url.searchParams.get('chat')), { timeout: HELLO_MS });
    await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });

    const model = page.getByTestId('model-picker');
    await expect(model).not.toHaveText('Model', { timeout: HELLO_MS });
    await model.click();

    const options = page.getByTestId('model-picker-option');
    await options.first().waitFor({ timeout: HELLO_MS });

    const values = await options.evaluateAll((rows) =>
      rows.map((row) => (row as HTMLElement).dataset.value ?? ''),
    );
    expect(values.length, 'the provider advertised no selectable model').toBeGreaterThan(0);
    const sessionId = new URL(page.url()).searchParams.get('chat')!;
    const database = new DatabaseSync(join(process.env.ATELIER_DATA_DIR!, 'workbench.db'), { readOnly: true });
    const row = database.prepare(
      "SELECT json FROM event WHERE session_id = ? AND type = 'session.menu' ORDER BY seq DESC LIMIT 1",
    ).get(sessionId) as { json: string };
    database.close();
    const durableMenu = JSON.parse(row.json) as Record<string, unknown>;
    expect(durableMenu.models, 'the live provider catalog was persisted in the chat').toBeUndefined();
    expect(values).toEqual([`${provider}-installed-old`, `${provider}-installed-other`]);
    for (const option of await options.all()) await expect(option).not.toHaveText('');

    const menu = page.getByTestId('model-picker-menu');
    await menu.screenshot({ path: `${SHOTS}/${provider === 'claude' ? 'model-menu-provider-catalog' : 'model-menu-codex-provider-catalog'}.png` });
    const current = await model.getAttribute('data-current');
    const selectable = values.find((value) => value !== current);
    if (selectable) {
      await options.nth(values.indexOf(selectable)).click();
      await expect(model).toHaveAttribute('data-current', selectable, { timeout: HELLO_MS });
    }

    // Replace the executable's catalog in place. A new session must ask that
    // same user installation again; rebuilding Atelier is neither required nor
    // able to influence this fixture.
    installProviderCatalog(provider, ['gpt-6-astra', `${provider}-installed-current`]);
    await page.getByTestId('new-chat-tool').click();
    await asking.waitFor({ timeout: HELLO_MS });
    await page.getByTestId(`new-chat-provider-${provider}`).click();
    await asking.getByRole('button', { name: 'Start chat' }).click();
    await page.waitForURL((url) => url.searchParams.get('chat') !== sessionId, { timeout: HELLO_MS });
    await expect(model).toHaveAttribute('data-current', 'gpt-6-astra', { timeout: HELLO_MS });
    await model.click();
    await expect(page.getByTestId('model-picker-option')).toHaveCount(2, { timeout: HELLO_MS });
    await expect(page.getByTestId('model-picker-option').first()).toHaveAttribute('data-value', 'gpt-6-astra');
    await page.getByTestId('model-picker-menu').screenshot({
      path: `${SHOTS}/${provider === 'claude' ? 'model-menu-provider-catalog' : 'model-menu-codex-provider-catalog'}.png`,
    });
  });

  test('an existing Codex chat refreshes its catalog after the installed provider changes', async ({ page, request }) => {
    installProviderCatalog('codex', ['codex-installed-old', 'codex-installed-other']);
    const project = await fixtureProject(request);
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await page.getByTestId('new-chat-tool').click();
    const asking = page.getByTestId('new-chat-provider-dialog');
    await asking.waitFor({ timeout: HELLO_MS });
    await page.getByTestId('new-chat-provider-codex').click();
    await asking.getByRole('button', { name: 'Start chat' }).click();
    await page.waitForURL((url) => Boolean(url.searchParams.get('chat')), { timeout: HELLO_MS });
    const existingChat = page.url();
    const model = page.getByTestId('model-picker');
    await expect(model).toHaveAttribute('data-current', 'codex-installed-old', { timeout: HELLO_MS });

    installProviderCatalog('codex', ['gpt-6-astra', 'codex-installed-old']);
    await restartInstance({
      binary: BINARY,
      serverPort: Number(process.env.BEADS_WEB_PORT),
      sidecarPort: Number(process.env.BEADS_WORKBENCH_PORT),
      env: process.env,
      healthUrl: `${process.env.BEADS_E2E_URL}/api/workbench/health`,
      logFile: join(process.env.WORKBENCH_E2E_RUN!, 'server.log'),
    });
    await page.goto(existingChat);
    await model.click();
    const options = page.getByTestId('model-picker-option');
    await expect(options).toHaveCount(2, { timeout: HELLO_MS });
    await expect(options.first()).toHaveAttribute('data-value', 'gpt-6-astra');
    await expect(model).toHaveAttribute('data-current', 'codex-installed-old');
    await page.getByTestId('model-picker-menu').screenshot({
      path: `${SHOTS}/model-menu-existing-chat-refreshed.png`,
    });

    const sessionId = new URL(existingChat).searchParams.get('chat')!;
    const database = new DatabaseSync(join(process.env.ATELIER_DATA_DIR!, 'workbench.db'), { readOnly: true });
    const rows = database.prepare(
      "SELECT json FROM event WHERE session_id = ? AND type = 'session.menu' ORDER BY seq",
    ).all(sessionId) as { json: string }[];
    database.close();
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) {
      const durableMenu = JSON.parse(row.json) as Record<string, unknown>;
      expect(durableMenu.models, 'the existing chat retained a provider catalog').toBeUndefined();
      expect(durableMenu.configOptions, 'the existing chat retained provider options').toBeUndefined();
    }
  });

  /**
   * Which models a provider offers depends on the account. A default the
   * chat's account does not list moves that chat to a model it does list, and
   * says so; the user's own default is left exactly as it was (bw-0a00g.1).
   */
  test('a default the account does not offer starts the chat on one it does, for that chat only', async ({ page, request }) => {
    installProviderCatalog('claude', ['claude-account-one', 'claude-account-two']);
    const settings = join(process.env.CLAUDE_CONFIG_DIR!, 'settings.json');
    const owned = JSON.stringify({ model: 'claude-not-on-this-account' });
    writeFileSync(settings, owned);
    try {
      const project = await fixtureProject(request);
      await page.goto(`/project?id=${project.id}&tab=chat`);
      await page.getByTestId('new-chat-tool').click();
      const asking = page.getByTestId('new-chat-provider-dialog');
      await asking.waitFor({ timeout: HELLO_MS });
      await page.getByTestId('new-chat-provider-claude').click();
      await asking.getByRole('button', { name: 'Start chat' }).click();
      await page.waitForURL((url) => Boolean(url.searchParams.get('chat')), { timeout: HELLO_MS });

      const model = page.getByTestId('model-picker');
      await expect(model).toHaveAttribute('data-current', 'claude-account-one', { timeout: HELLO_MS });
      await expect(page.getByText(
        "This account doesn't offer claude-not-on-this-account, so this chat uses claude-account-one.",
      )).toBeVisible({ timeout: HELLO_MS });
      await page.getByTestId('chat-tab').screenshot({ path: `${SHOTS}/model-fallback-for-account.png` });

      const sessionId = new URL(page.url()).searchParams.get('chat')!;
      const database = new DatabaseSync(join(process.env.ATELIER_DATA_DIR!, 'workbench.db'), { readOnly: true });
      const row = database.prepare('SELECT model FROM session WHERE id = ?').get(sessionId) as { model: string };
      database.close();
      expect(row.model).toBe('claude-account-one');
      expect(readFileSync(settings, 'utf8'), 'the user default was changed').toBe(owned);
    } finally {
      rmSync(settings, { force: true });
    }
  });

  /** A full ID the adapter takes for a listed model is no reason to move. */
  test('a default the adapter takes for a listed model keeps the chat on it, with no notice', async ({ page, request }) => {
    installProviderCatalog('claude', ['claude-account-one', 'claude-account-two']);
    const settings = join(process.env.CLAUDE_CONFIG_DIR!, 'settings.json');
    writeFileSync(settings, JSON.stringify({ model: 'claude-account-two-20260101' }));
    try {
      const project = await fixtureProject(request);
      await page.goto(`/project?id=${project.id}&tab=chat`);
      await page.getByTestId('new-chat-tool').click();
      const asking = page.getByTestId('new-chat-provider-dialog');
      await asking.waitFor({ timeout: HELLO_MS });
      await page.getByTestId('new-chat-provider-claude').click();
      await asking.getByRole('button', { name: 'Start chat' }).click();
      await page.waitForURL((url) => Boolean(url.searchParams.get('chat')), { timeout: HELLO_MS });
      await expect(page.getByTestId('model-picker')).toHaveAttribute('data-current', 'claude-account-two', { timeout: HELLO_MS });
      await expect(page.getByText("This account doesn't offer")).toHaveCount(0);
    } finally {
      rmSync(settings, { force: true });
    }
  });
});
