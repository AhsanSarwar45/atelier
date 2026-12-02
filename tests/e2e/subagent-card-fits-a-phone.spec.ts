import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type Locator } from '@playwright/test';

// A phone, not a narrow desktop window: touch, mobile layout and a 2x screen.
test.use({ viewport: { width: 432, height: 1000 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2 });

/**
 * A running subagent's card stays inside its box on a phone.
 *
 * The owner's report: on a phone the subagent card's prompt line and its
 * "Running · sed -n …" line ran past the card's right edge. Both are long
 * single lines, so this starts a real subagent with a long prompt and a long
 * command, and measures every piece of its card against the card's edge.
 *
 * Run: BEADS_E2E_LIVE_PROVIDERS=1 scripts/workbench-e2e.sh tests/e2e/subagent-card-fits-a-phone.spec.ts
 */

const SHOTS = 'tests/results/subagent-card-fits-a-phone';

test.skip(process.env.BEADS_E2E_LIVE_PROVIDERS !== '1', 'needs a live provider to start a real subagent');

test('a running subagent card keeps its prompt and its status line inside the card on a phone', async ({ page, request }) => {
  test.setTimeout(300_000);
  mkdirSync(SHOTS, { recursive: true });
  const folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-subagent-phone-')));
  const made = await request.post('/api/projects', { data: { name: 'Subagent phone', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  let sessionId: string | undefined;
  try {
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    const started = await request.post('/api/workbench/command', {
      data: { type: 'session.start', provider: 'claude', projectId: project.id, projectPath: folder, permissionMode: 'bypassPermissions' },
    });
    expect(started.ok(), await started.text()).toBe(true);
    sessionId = ((await started.json()) as { id: string }).id;

    const command = `sed -n 100,135p ${folder}/server/src/workbench/a-long-file-name-for-the-status-line.rs; python3 -c 'import time; time.sleep(120)'`;
    const asked = [
      'Do exactly this, with no commentary.',
      'Use the Agent tool with run_in_background: true, subagent_type general-purpose and the description "Rename kit, provider and helper names across the app", with this prompt:',
      `"Read ${folder}/fix-brief.md and follow it. You are working in a long folder. Run this one Bash command in the foreground and nothing else: ${command}"`,
      'Then reply with only the word STARTED.',
    ].join('\n');
    const sent = await request.post('/api/workbench/command', { data: { type: 'prompt.send', sessionId, text: asked } });
    expect(sent.ok(), await sent.text()).toBe(true);

    await page.goto(`/project?id=${project.id}&tab=chat&chat=${sessionId}`);
    const show = page.getByRole('button', { name: 'Show chat details' });
    const row = page.getByTestId('subagent-row').first();
    await expect(async () => {
      if (!(await row.isVisible()) && (await show.isVisible())) await show.click();
      await expect(row).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 180_000 });
    // Wait for the long command to be the card's status line.
    await expect(row.getByTestId('subagent-state')).toContainText('sed', { timeout: 120_000 });
    await page.waitForTimeout(1_000);
    await page.screenshot({ path: `${SHOTS}/phone.png` });

    const card = row.getByTestId('agent-card');
    expect(await spill(card), 'every piece of the card ends inside it').toEqual([]);

    // The owner's phone laid the card's pressable part out at its full text
    // width, past the card's own width. Force that layout here: the card must
    // still show nothing past its border.
    await page.addStyleTag({ content: '[data-testid="subagent-open"] > * { width: max-content !important; max-width: none !important; }' });
    await page.screenshot({ path: `${SHOTS}/full-width-contents.png` });
    expect(await spill(card), 'contents laid out at full width still stop at the card border').toEqual([]);
  } finally {
    if (sessionId) await request.post('/api/workbench/command', { data: { type: 'session.close', sessionId } });
    await request.delete(`/api/projects/${project.id}`);
    rmSync(folder, { recursive: true, force: true });
  }
});

/**
 * What shows past the card's right edge: each piece's right edge, cut by every
 * box between it and the card that clips its contents.
 */
async function spill(card: Locator): Promise<string[]> {
  return card.evaluate((box) => {
    const edge = box.getBoundingClientRect().right;
    const out: string[] = [];
    for (const piece of box.querySelectorAll<HTMLElement>('*')) {
      let right = piece.getBoundingClientRect().right;
      for (let up = piece.parentElement; up && up !== box.parentElement; up = up.parentElement) {
        if (getComputedStyle(up).overflowX !== 'visible') right = Math.min(right, up.getBoundingClientRect().right);
      }
      if (right > edge + 0.5) out.push(`${piece.dataset.testid ?? piece.dataset.slot ?? piece.tagName} shows to ${Math.round(right)}, past ${Math.round(edge)}`);
    }
    if (edge > window.innerWidth + 0.5) out.push(`the card ends at ${Math.round(edge)}, past the screen at ${window.innerWidth}`);
    return out;
  });
}
