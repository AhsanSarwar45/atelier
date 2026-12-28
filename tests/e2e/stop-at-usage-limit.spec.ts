import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * Settings → Usage limits gives every account its own stop level: a switch
 * and a slider, each kept by the server
 * (docs/designs/stop-at-usage-limit.md).
 *
 * What happens when an account then reaches its level is proved in
 * `server/tests/it/usage_stop.rs` against the real registry: a live provider
 * cannot be made to fill its plan on demand.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/stop-at-usage-limit.spec.ts
 */

const SHOTS = join(process.cwd(), 'tests', 'results', 'stop-at-usage-limit');

type Saved = { stopAt: Record<string, number>; stopped: string[] };

/** A reading of `profile`'s usage as the server's live feed would carry it. */
function usageFrame(profile: string): string {
  const at = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
  const window = (key: string, label: string, percent: number, hours: number, spanSeconds: number) => ({
    key,
    label,
    percent,
    resetsAt: at(hours),
    severity: percent >= 80 ? 'warning' : 'normal',
    spanSeconds,
  });
  const usage = {
    available: true,
    plan: 'max',
    windows: [
      window('session', '5-hour', 46, 2, 18_000),
      window('week', 'Week', 88, 70, 604_800),
      window('week-opus', 'Opus week', 61, 70, 604_800),
    ],
    credits: null,
    driving: [],
    resets: null,
    at: new Date().toISOString(),
  };
  return JSON.stringify({ tag: 'workbench', data: JSON.stringify({ kind: 'usage', provider: 'claude', profile, usage }) });
}

test('each account gets a stop level that the server keeps', async ({ page, request }) => {
  mkdirSync(SHOTS, { recursive: true });
  await page.setViewportSize({ width: 1280, height: 800 });
  const made = await request.post('/api/workbench/command', {
    data: { type: 'profile.create', provider: 'claude', name: 'Overage' },
  });
  expect(made.ok(), await made.text()).toBeTruthy();
  const { profile } = (await made.json()) as { profile: { id: string } };
  const key = `claude/${profile.id}`;
  const saved = async () => (await (await request.get('/api/settings/limits')).json()) as Saved;

  // The live feed passes through untouched; the test adds one usage reading
  // to it, since an account in a throwaway stack has none.
  let toPage: ((text: string) => void) | null = null;
  await page.routeWebSocket(/\/api\/live/, (socket) => {
    socket.connectToServer();
    toPage = (text) => socket.send(text);
  });
  const read = async () => {
    await expect.poll(() => toPage !== null).toBe(true);
    toPage!(usageFrame(profile.id));
  };

  await page.goto('/settings?section=limits');
  await expect(page.getByTestId('limit-auto-resume')).toBeVisible();
  const toggle = page.getByTestId(`limit-stop-${key}`);
  await expect(toggle).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByTestId('limit-stop-claude/system')).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByTestId(`limit-stop-level-${key}`)).toHaveCount(0);
  await page.screenshot({ path: join(SHOTS, 'limits.png'), fullPage: true, animations: 'disabled' });

  // On, it stops at the plan's own limit until a level is picked.
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId(`limit-stop-status-${key}`)).toHaveText('Stops at 100%');
  await expect.poll(async () => (await saved()).stopAt).toEqual({ [key]: 100 });

  // The slider saves where it rests.
  const slider = page.getByTestId(`limit-stop-level-${key}`);
  await slider.fill('85');
  await expect(page.getByTestId(`limit-stop-value-${key}`)).toHaveText('85%');
  await expect(page.getByTestId(`limit-stop-status-${key}`)).toHaveText('Stops at 85%');
  await expect.poll(async () => (await saved()).stopAt).toEqual({ [key]: 85 });

  // Arrow keys move it one point at a time.
  await slider.focus();
  for (let i = 0; i < 10; i++) await slider.press('ArrowRight');
  await expect(page.getByTestId(`limit-stop-value-${key}`)).toHaveText('95%');
  await expect.poll(async () => (await saved()).stopAt).toEqual({ [key]: 95 });
  // The live usage is drawn against the level: a bar per window, a marker
  // where the account stops, and a warning within ten points of it.
  await read();
  const account = page.getByTestId(`limit-stop-account-${key}`);
  await expect(account.getByTestId('limit-stop-window')).toHaveCount(3);
  await expect(account.getByTestId('limit-stop-window').nth(1)).toHaveAttribute('data-percent', '88');
  await expect(account.getByTestId('limit-stop-marker').first()).toHaveAttribute('style', /left: 95%/);
  await expect(page.getByTestId(`limit-stop-status-${key}`)).toHaveText('Near 95%');

  await page.getByTestId('limit-stop-claude/system').click();
  await expect.poll(async () => (await saved()).stopAt).toEqual({ [key]: 95, 'claude/system': 100 });
  await expect(page.getByTestId('limit-stop-claude/system')).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId('limit-stop-claude/system')).toBeEnabled();
  await page.screenshot({ path: join(SHOTS, 'limits-on.png'), fullPage: true, animations: 'disabled' });

  // It survives a reload, and the resume switch beside it is left alone.
  toPage = null;
  await page.reload();
  await expect(page.getByTestId(`limit-stop-level-${key}`)).toHaveValue('95');
  await expect(page.getByTestId('limit-auto-resume')).toHaveAttribute('aria-checked', 'false');
  expect((await saved()).stopped).toEqual([]);

  await page.setViewportSize({ width: 390, height: 844 });
  await read();
  await expect(page.getByTestId(`limit-stop-account-${key}`).getByTestId('limit-stop-window')).toHaveCount(3);
  await page.screenshot({ path: join(SHOTS, 'limits-phone.png'), fullPage: true, animations: 'disabled' });

  await page.getByTestId(`limit-stop-${key}`).click();
  await page.getByTestId('limit-stop-claude/system').click();
  await expect(page.getByTestId(`limit-stop-${key}`)).toHaveAttribute('aria-checked', 'false');
  await expect.poll(async () => (await saved()).stopAt).toEqual({});

  await request.post('/api/workbench/command', { data: { type: 'profile.delete', provider: 'claude', id: profile.id } });
});
