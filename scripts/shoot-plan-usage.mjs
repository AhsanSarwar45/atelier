/**
 * The two screenshots this job is judged on: the chat's top line saying how much of
 * the plan's shortest window has run out, when it comes back, and how much of the
 * longer one has gone beside it — and the panel either chip opens.
 *
 * Costs nothing to run: the figure comes from the SDK's own usage channel, not
 * from a turn, so no message is ever sent in the chat this opens.
 *
 *   BEADS_E2E_URL=http://127.0.0.1:3018 node scripts/shoot-plan-usage.mjs
 *
 * `PROVIDER=<id>` picks the provider; otherwise the first one installed.
 *
 * Wants an instance built from THIS worktree with its own settings DB, never
 * the user's board — `scripts/workbench-e2e.sh` sets exactly that up.
 */
import { mkdirSync } from 'node:fs';
import { dirname } from 'node:path';

import { chromium } from 'playwright';

import { liveProvider } from './live-provider.mjs';

const screen = process.env.BEADS_E2E_URL ?? 'http://127.0.0.1:3018';
const api = process.env.BEADS_E2E_BACKEND ?? screen;
const chipOut = process.argv[2] ?? 'tests/results/plan-chip.png';
const panelOut = process.argv[3] ?? 'tests/results/plan-panel.png';

/** What the sidecar itself says, so the log carries the number the screenshot shows. */
const { provider } = await liveProvider(api);
const usage = await (await fetch(`${api}/api/workbench/usage?provider=${provider}`)).json();
console.log(`usage: ${JSON.stringify(usage.windows)}`);
if (!usage.available) {
  console.log('SKIP: plan usage unavailable');
  process.exit(1);
}

/** A project of our own, marked as a test one so it stays off the user's dashboard. */
const here = process.cwd();
const existing = await (await fetch(`${api}/api/projects?include_test=true`)).json();
const project =
  existing.find((p) => p.path === here) ??
  (await (
    await fetch(`${api}/api/projects`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ name: 'plan-usage-shot', path: here, isTest: true }),
    })
  ).json());

const started = await (
  await fetch(`${api}/api/workbench/command`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ type: 'session.start', projectId: project.id, projectPath: project.path, provider }),
  })
).json();

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1100, height: 900 } });
// The fixture project is marked as a test one so it stays off any dashboard,
// and that same filtering hides it from its OWN tab: the page resolves a
// project out of the plain list. So this page asks for test projects too,
// exactly as the end-to-end spec does.
await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
  if (route.request().method() !== 'GET') return await route.continue();
  const url = new URL(route.request().url());
  url.searchParams.set('include_test', 'true');
  await route.continue({ url: url.toString() });
});
await page.goto(`${screen}/project?id=${project.id}&tab=chat&chat=${started.id}`);

const chipOf = (window) => page.locator(`[data-testid="plan-chip"][data-window="${window}"]`);
const [first, second] = usage.windows.filter((window) => window.chip);
if (!first || !second) {
  console.log('SKIP: this provider does not report two windows');
  process.exit(1);
}
const chip = chipOf(first.key);
await chip.waitFor({ timeout: 60_000 });
const week = chipOf(second.key);
await week.waitFor({ timeout: 60_000 });
const said = (await chip.textContent())?.trim() ?? '';
const saidWeek = (await week.textContent())?.trim() ?? '';
console.log(`usage: ${said} | ${saidWeek}`);
// Both figures, drawn: the week was once in a hover tooltip only, which is a
// figure the user does not have and a screenshot cannot show (bw-malh.5).
if (!/\d+%/.test(said) || !/\d+%/.test(saidWeek)) {
  console.log('a window has no percentage');
  process.exit(1);
}

// The line, not the whole window: what is being claimed is one strip of pixels
// at the top of the chat, and a full-page shot of an empty transcript hides it.
mkdirSync(dirname(chipOut), { recursive: true });
mkdirSync(dirname(panelOut), { recursive: true });
await page.locator('[data-testid="chat-tab"] > div').first().screenshot({ path: chipOut });

// Opened from the keyboard, not the mouse: this chip is the only way into the
// usage view in the app, so a reader who does not use a mouse has no other
// way in (bw-malh.7). Focus has to land ON it, and Enter has to open it.
await chip.focus();
const focused = await page.evaluate(() => document.activeElement?.getAttribute('data-window') ?? '');
if (focused !== first.key) {
  console.log(`usage chip is not focused; focused element: ${focused || 'none'}`);
  process.exit(1);
}
await page.keyboard.press('Enter');
const panel = page.getByTestId('usage-view');
await panel.waitFor({ timeout: 30_000 });
await page.waitForTimeout(400);
const windows = await page.getByTestId('usage-window').count();
console.log(`usage windows: ${windows}`);
await panel.screenshot({ path: panelOut });

await browser.close();
// The chat this opened is closed again: a run that leaves chats behind puts
// them on the user's list (bw-6m6w).
await fetch(`${api}/api/workbench/command`, {
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ type: 'session.stop', sessionId: started.id }),
});
console.log(`wrote ${chipOut} and ${panelOut}`);
