import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { addOwnServer, localServer } from './fixture-own-server';
import { serve, type StandInService } from './fixtures/connectors/service';

/**
 * A connector is one sign-in to a service that agents use, given to the
 * accounts and the projects it is for (docs/designs/connectors.md).
 *
 * The service is a stand-in on this computer, which the app knows from a
 * definition of its own, so no network or account is needed.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/connectors.spec.ts
 */

const results = 'tests/results/connectors';
const definitions = join(__dirname, 'fixtures/connectors/definitions');
const service = JSON.parse(readFileSync(join(definitions, 'acme-notes.json'), 'utf8')) as { id: string; name: string; server: { url: string } };
const DESKTOP = { width: 1280, height: 900 };
const PHONE = { width: 390, height: 844 };

// They share the stand-in.
test.describe.configure({ mode: 'default' });

type Account = { provider: string; profileId: string };
type Listed = { connectors: { id: string; service: string | null; name: string }[]; accounts: Account[] };

let standIn: StandInService;
/** A second Claude account, and the two projects. */
let work: Account;
let site: string;
let docs: string;

async function command<T>(request: APIRequestContext, type: string, more = {}): Promise<T> {
  const answer = await request.post('/api/workbench/command', { data: { type, ...more } });
  expect(answer.ok(), await answer.text()).toBeTruthy();
  return (await answer.json()) as T;
}
const listed = (request: APIRequestContext) => command<Listed>(request, 'connectors.list');

test.beforeAll(async ({ request }) => {
  mkdirSync(results, { recursive: true });
  standIn = await serve(service.server.url);
  const made = await command<{ profile: { id: string } }>(request, 'profile.create', { provider: 'claude', name: 'Work' });
  work = { provider: 'claude', profileId: made.profile.id };
  const project = async (name: string) => {
    const path = join(process.env.WORKBENCH_E2E_RUN!, 'connectors', name);
    mkdirSync(path, { recursive: true });
    // Not marked as a test's: such a project is not offered to a connector.
    const answer = await request.post('/api/projects', { data: { name, path } });
    expect(answer.ok(), await answer.text()).toBeTruthy();
    return ((await answer.json()) as { id: string }).id;
  };
  site = await project('Acme Site');
  docs = await project('Acme Docs');
});

test.afterAll(async ({ request }) => {
  await standIn?.close();
  if (work) await command(request, 'profile.delete', work);
  for (const id of [site, docs]) if (id) await request.delete(`/api/projects/${id}`);
});

const key = ({ provider, profileId }: Account) => `${provider}:${profileId}`;
const accountTab = ({ provider, profileId }: Account) => `/settings?section=${provider}&tab=connectors&account=${profileId}`;
const projectPage = (id: string) => `/project?id=${id}&settings=connectors`;

/** Save the screen once nothing on it moves. */
async function shoot(page: Page, name: string) {
  await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished)));
  expect(await page.evaluate(() => document.documentElement.scrollWidth), 'nothing is wider than the screen').toBeLessThanOrEqual(page.viewportSize()!.width);
  await page.screenshot({ path: join(results, `${name}.png`) });
}

for (const [size, viewport] of [['desktop', DESKTOP], ['phone', PHONE]] as const) {
  test(`a service is connected, given to accounts and projects, taken back and disconnected, on a ${size}`, async ({ page, request }) => {
    test.setTimeout(90_000);
    await page.setViewportSize(viewport);
    const { accounts } = await listed(request);
    const system: Account = { provider: 'claude', profileId: 'system' };
    const others = accounts.filter((account) => ![system, work].some((one) => key(one) === key(account)));
    expect(others.length).toBeGreaterThan(0);

    // Both Claude accounts get it, Work in one of the two projects.
    await page.goto('/settings?section=connectors');
    await page.getByTestId('connector-add-button').click();
    await page.getByTestId(`connector-service-${service.id}`).click();
    const form = page.getByTestId('connector-connect-form');
    for (const account of others) await form.getByTestId(`connector-account-${key(account)}`).getByRole('checkbox').uncheck();
    await form.getByTestId(`connector-account-${key(work)}`).getByTestId('connector-projects').click();
    await page.getByTestId(`connector-project-${docs}`).uncheck();
    await shoot(page, `${size}-projects`);
    await page.keyboard.press('Escape');
    await shoot(page, `${size}-connect`);

    // The service's own page signs in, and the app goes on by itself.
    const opened = page.waitForEvent('popup');
    await form.getByTestId('connector-submit').click();
    const signIn = await opened;
    await signIn.getByRole('link', { name: 'Allow as you@acme.com' }).click();
    await expect(page.getByText(`${service.name} connected`).first()).toBeVisible();
    const { id } = (await listed(request)).connectors.find((one) => one.service === service.id)!;
    await expect(page.getByTestId(`connector-${id}`)).toContainText('you@acme.com');
    await expect(page.getByTestId('connector-add')).toBeHidden();
    await shoot(page, `${size}-connected`);

    // Each account's tab says whether it has it.
    const here = page.getByTestId(`connector-switch-${id}`);
    await page.goto(accountTab(others[0]));
    await expect(here).not.toBeChecked();
    await page.goto(accountTab(work));
    await expect(here).toBeChecked();
    await shoot(page, `${size}-account`);

    // So does each project's page, for each account.
    const having = async (project: string, account: Account, has: boolean) => {
      await page.goto(projectPage(project));
      await page.getByTestId(`connector-${id}-open`).click();
      await expect(page.getByTestId(`connector-switch-${id}-${key(account)}`)).toBeChecked({ checked: has });
    };
    await having(docs, work, false);
    await having(docs, system, true);
    await having(site, work, true);
    await shoot(page, `${size}-project`);

    // Taken from the account on its tab, it is gone from the account's projects.
    await page.goto(accountTab(work));
    await here.click();
    await expect(here).not.toBeChecked();
    await having(site, work, false);
    await having(site, system, true);

    // It reads only, unless told otherwise. Disconnecting names who loses it, and signs out at the service.
    await page.goto(`/settings?section=connectors&connector=${id}`);
    const tool = (name: string) => page.getByTestId('connector-tools').getByRole('listitem').filter({ hasText: name });
    await expect(tool('search')).toHaveAttribute('data-allowed', 'true');
    await expect(tool('write')).toHaveAttribute('data-allowed', 'false');
    await shoot(page, `${size}-connector`);
    expect(standIn.signIns.size).toBe(1);
    await page.getByTestId('connector-disconnect').click();
    const confirm = page.getByTestId('connector-disconnect-confirm');
    await expect(confirm).toContainText(`Disconnect ${service.name}`);
    await expect(confirm).toContainText('These accounts lose it:');
    await expect(confirm).toContainText('System');
    await expect(confirm).not.toContainText('Work');
    await shoot(page, `${size}-disconnect`);
    await confirm.getByTestId('connector-disconnect-yes').click();
    await expect(page.getByTestId(`connector-${id}`)).toBeHidden();
    await expect.poll(() => standIn.signIns.size).toBe(0);
    expect((await listed(request)).connectors.map((one) => one.id)).not.toContain(id);
  });
}

test('a custom MCP server is added by its command', async ({ page, request }) => {
  await page.setViewportSize(DESKTOP);
  const name = 'Acme Tools';
  await page.goto('/settings?section=connectors');
  await page.getByTestId('connector-add-button').click();
  await page.getByTestId('connector-custom').click();
  await page.getByTestId('connector-custom-name').fill(name);
  await page.getByTestId('connector-custom-kind-command').click();
  const { command: program, args } = localServer('acme-tools');
  await page.getByTestId('connector-custom-command').fill([program, ...args].join(' '));
  await page.getByTestId('connector-submit').click();
  await expect(page.getByText(`${name} connected`).first()).toBeVisible();

  // It was started and answered with its tool.
  const { id } = (await listed(request)).connectors.find((one) => one.name === name)!;
  await expect(page.getByTestId(`connector-${id}`)).toContainText('Runs on this computer');
  await page.getByTestId(`connector-${id}-open`).click();
  await expect(page.getByTestId('connector-tools').getByRole('listitem')).toContainText(['whoami']);
});

test('a server in an account’s own settings is imported', async ({ page, request }) => {
  await page.setViewportSize(DESKTOP);
  const own = 'acme-own';
  await addOwnServer(request, { provider: 'codex', id: own, config: localServer(own) });
  await page.goto('/settings?section=connectors');
  await page.getByTestId('connector-import-button').click();
  const sheet = page.getByTestId('connector-import');
  // Only this one: the run's accounts can have others.
  const rows = sheet.getByRole('listitem');
  await expect(rows.filter({ hasText: own })).toBeVisible();
  for (const row of await rows.filter({ hasNotText: own }).all()) await row.getByRole('checkbox').uncheck();
  await shoot(page, 'desktop-import');
  await page.getByTestId('connector-import-submit').click();
  await expect(page.getByText('Connector imported').first()).toBeVisible();
  await expect(sheet).toBeHidden();

  // It is a connector now, on the account that had it and on no other.
  const { id } = (await listed(request)).connectors.find((one) => one.name === own)!;
  await expect(page.getByTestId(`connector-${id}`)).toBeVisible();
  const here = page.getByTestId(`connector-switch-${id}`);
  await page.goto(accountTab({ provider: 'codex', profileId: 'system' }));
  await expect(here).toBeChecked();
  await page.goto(accountTab(work));
  await expect(here).not.toBeChecked();
});

test('an agent shows a connector by its name, and is told of one that does not exist', () => {
  const env = { ...process.env };
  // Not the chat that runs this test.
  delete env.ATELIER_CHAT_SESSION_ID;
  const show = (...control: string[]) => {
    const ran = spawnSync(process.env.ATELIER_BINARY!, ['app', 'show', ...control], { cwd: process.env.WORKBENCH_E2E_RUN, encoding: 'utf8', env });
    return { shown: ran.status === 0, said: ran.stdout + ran.stderr };
  };
  expect(show('connector', `id=${service.name}`)).toEqual({ shown: true, said: expect.stringContaining(`"params":{"id":"${service.id}"}`) });
  expect(show('connector', 'id=no-such-service')).toEqual({ shown: false, said: expect.stringContaining('no service called no-such-service') });
  expect(show('mcp.server', 'provider=codex', 'account=system', 'id=no-such-server')).toEqual({ shown: false, said: expect.stringContaining('no service called no-such-server') });
});
