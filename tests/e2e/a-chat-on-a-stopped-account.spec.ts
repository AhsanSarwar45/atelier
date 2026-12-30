import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * A new chat can still be made on an account stopped at its usage stop level
 * (docs/designs/stop-at-usage-limit.md). It opens like any other chat, says
 * why nothing can be sent, and keeps what is typed; once the usage falls back
 * under the level it can send again.
 *
 * The server reads the account's usage from a stand-in for the Claude account
 * API, so the stop is the server's own, reached the way a real one is.
 *
 * Run: ATELIER_CLAUDE_API_URL=http://127.0.0.1:<free port> \
 *      scripts/workbench-e2e.sh tests/e2e/a-chat-on-a-stopped-account.spec.ts
 */

const SHOTS = join(process.cwd(), 'tests', 'results', 'a-chat-on-a-stopped-account');
const API = process.env.ATELIER_CLAUDE_API_URL;

test.skip(!API, 'Needs ATELIER_CLAUDE_API_URL pointing at a free local port');

/** The Claude account API, answering every usage read with `percent.now`. */
function standIn(percent: { now: number }): Promise<Server> {
  const at = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
  const server = createServer((request, response) => {
    if (!request.url?.startsWith('/api/oauth/usage')) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'application/json' }).end(
      JSON.stringify({
        five_hour: { utilization: percent.now, resets_at: at(2) },
        seven_day: { utilization: 40, resets_at: at(70) },
      }),
    );
  });
  return new Promise((resolve) => server.listen(Number(new URL(API!).port), '127.0.0.1', () => resolve(server)));
}

test('a new chat on a stopped account opens and says why it cannot send', async ({ page, request }) => {
  test.setTimeout(300_000);
  mkdirSync(SHOTS, { recursive: true });
  expect(new URL(process.env.BEADS_E2E_URL!).port).not.toBe('3008');
  const percent = { now: 92 };
  const api = await standIn(percent);
  const folder = join(process.env.WORKBENCH_E2E_RUN!, 'stopped-project');
  mkdirSync(folder, { recursive: true });
  const listed = await request.post('/api/projects', { data: { name: 'Stopped account', path: folder, isTest: true } });
  expect(listed.status(), await listed.text()).toBe(201);
  const project = (await listed.json()) as { id: string };
  const made = await request.post('/api/workbench/command', {
    data: { type: 'profile.create', provider: 'claude', name: 'Overage' },
  });
  expect(made.ok(), await made.text()).toBeTruthy();
  const { profile } = (await made.json()) as { profile: { id: string } };
  const key = `claude/${profile.id}`;
  /** The app's own update notice, which a throwaway stack can show over the box. */
  const hideUpdateNotice = async () => {
    const notice = page.getByTestId('update-banner');
    if (await notice.isVisible()) await notice.getByRole('button', { name: 'Dismiss' }).click();
  };
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  try {
    // Signed in, as far as the server can tell: the stand-in takes any token.
    const home = join(process.env.ATELIER_DATA_DIR!, 'profiles', 'claude', profile.id);
    mkdirSync(home, { recursive: true });
    writeFileSync(
      join(home, '.credentials.json'),
      JSON.stringify({
        claudeAiOauth: { accessToken: 'stand-in', expiresAt: Date.now() + 86_400_000, subscriptionType: 'max' },
      }),
    );
    const saved = await request.put('/api/settings/limits', { data: { autoResume: false, stopAt: { [key]: 90 } } });
    expect(saved.ok(), await saved.text()).toBeTruthy();
    await expect
      .poll(async () => ((await (await request.get('/api/settings/limits')).json()) as { stopped: string[] }).stopped, {
        timeout: 90_000,
        message: 'the server never stopped the account at 92% against a level of 90%',
      })
      .toContain(key);

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    await page.goto(`/project?id=${project.id}&tab=chat`);
    await page.getByTestId('new-chat-tool').click();
    await page.getByTestId('new-chat-provider-claude').click();
    await page.getByTestId(`new-chat-profile-${profile.id}`).click();
    await page.getByTestId('new-chat-provider-dialog').getByRole('button', { name: 'Start chat' }).click();
    await page.waitForURL((url) => Boolean(url.searchParams.get('chat')));
    const chat = new URL(page.url()).searchParams.get('chat')!;

    // The chat was made and stays on screen, and says why it cannot send.
    const banner = page.getByTestId('usage-stopped');
    await expect(banner).toBeVisible({ timeout: 30_000 });
    await expect(banner).toHaveAttribute('data-level', '90');
    await expect(banner).toContainText('stop level of 90%');
    await expect(page.getByText('Stopped: usage at 90%')).toBeVisible();
    await expect(page.getByTestId('account-picker')).toHaveAttribute('data-current', profile.id);
    const rows = (await (await request.get(`/api/workbench/sessions?project=${project.id}`)).json()) as { id: string; state: string }[];
    expect(rows.find((row) => row.id === chat)?.state, 'it has no agent').toBe('dormant');

    // What is typed is kept, and nothing is sent.
    const composer = page.getByTestId('composer');
    await composer.fill('Plan the release');
    await expect(page.getByTestId('send-button')).toBeDisabled();
    await composer.press('Enter');
    await expect(composer).toContainText('Plan the release');
    await expect(page.getByTestId('user-message')).toHaveCount(0);
    await hideUpdateNotice();
    await page.screenshot({ path: join(SHOTS, 'desktop.png'), animations: 'disabled' });

    // Read again from the start: still made, still stopped.
    await page.reload();
    await expect(page.getByTestId('usage-stopped')).toBeVisible({ timeout: 30_000 });

    await page.setViewportSize({ width: 390, height: 844 });
    // The rail is a drawer at this width and covers the update notice, so close it first.
    if ((await page.getByTestId('chat-right-rail').getAttribute('data-open')) === 'true') {
      await page.getByTestId('chat-right-rail-toggle').click();
    }
    await hideUpdateNotice();
    await expect(page.getByTestId('usage-stopped')).toBeVisible();
    await page.screenshot({ path: join(SHOTS, 'phone.png'), animations: 'disabled' });
    await page.setViewportSize({ width: 1280, height: 800 });

    // The usage falls back under the level: the chat may send again.
    percent.now = 50;
    await expect(page.getByTestId('usage-stopped')).toHaveCount(0, { timeout: 150_000 });
    await expect(page.getByTestId('send-button')).toBeEnabled();
    expect(errors).toEqual([]);
  } finally {
    await request.put('/api/settings/limits', { data: { autoResume: false, stopAt: {} } });
    await request.post('/api/workbench/command', { data: { type: 'profile.delete', provider: 'claude', profileId: profile.id } });
    await request.delete(`/api/projects/${project.id}`);
    rmSync(folder, { recursive: true, force: true });
    await new Promise((resolve) => api.close(resolve));
  }
});
