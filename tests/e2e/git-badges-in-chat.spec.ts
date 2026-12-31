import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { chromium, expect, test } from '@playwright/test';

import { aChatSomebodyElseIsIn, aProjectOfItsOwn, openChatTab } from './fixture-external';

// Run with scripts/workbench-e2e.sh and the worktree's private Chrome.
const branch = 'feature/' + 'chat-message-rendering-'.repeat(4) + 'review';
for (const width of [390, 1280]) {
  test(`Git badges in a ${width}px chat open the right diff without switching branches`, async ({ request }) => {
    const { CDP_URL, BEADS_E2E_URL, WORKBENCH_E2E_RUN } = process.env;
    if (!CDP_URL || !BEADS_E2E_URL || !WORKBENCH_E2E_RUN) throw new Error('An isolated Atelier instance and Chrome are required');
    const browser = await chromium.connectOverCDP(CDP_URL);
    const context = await browser.newContext({
      baseURL: BEADS_E2E_URL, viewport: { width, height: 844 }, hasTouch: width < 600, colorScheme: 'dark',
    });
    const page = await context.newPage();
    const project = await aProjectOfItsOwn(request, 'git-badges');
    const git = (...args: string[]) => execFileSync('git', args, { cwd: project.path, encoding: 'utf8' }).trim();
    let chat: ReturnType<typeof aChatSomebodyElseIsIn> | undefined;
    try {
      git('init', '-b', 'main');
      git('config', 'user.name', 'Test Author');
      git('config', 'user.email', 'test@example.invalid');
      git('config', 'commit.gpgsign', 'false');
      const commit = (text: string) => {
        writeFileSync(join(project.path, 'notes.md'), text + '\n');
        git('add', 'notes.md');
        git('commit', '-m', text);
        return git('rev-parse', 'HEAD');
      };
      const first = commit('Add notes');
      const tip = commit('Review notes');
      git('branch', branch);
      const head = commit('Publish notes');
      const short = first.slice(0, 8);
      chat = aChatSomebodyElseIsIn(project.path, 'Can you review commit ' + short + '?');
      chat.says('The change is on `main`. Compare it with `' + branch + '`.\n\nRun `git show ' + short + '` to review it.');
      await page.route(/\/api\/projects(\?.*)?$/, async route => {
        const url = new URL(route.request().url());
        url.searchParams.set('include_test', 'true');
        await route.continue({ url: url.href });
      });
      await openChatTab(page, project);
      if (width < 600) await page.getByTestId('chat-rail-toggle').tap();
      await page.locator(`[data-external-id="${chat.id}"]`).getByTestId('row-name').click();
      const transcript = page.getByTestId('transcript');
      await expect(transcript.getByText('git show ' + short, { exact: true })).toBeVisible();
      const change = transcript.getByRole('button', { name: new RegExp('commit.*' + short, 'i') });
      const ref = transcript.getByRole('button', { name: new RegExp('branch.*' + branch, 'i') });
      await expect(change.locator('svg.lucide-git-commit-horizontal')).toBeVisible();
      await expect(ref.locator('svg.lucide-git-branch')).toBeVisible();
      await expect(transcript.getByRole('button', { name: /branch.*main/i })).toBeVisible();
      expect(await transcript.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
      expect(await ref.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
      await page.screenshot({ path: join(WORKBENCH_E2E_RUN, `git-badges-${width}.png`) });
      if (width < 600) await ref.tap();
      else await change.press('Enter');
      await expect(page.getByTestId('commit-details')).toHaveAttribute('data-sha', width < 600 ? tip : first);
      expect(git('branch', '--show-current')).toBe('main');
      expect(git('rev-parse', 'HEAD')).toBe(head);
    } finally {
      await context.close();
      chat?.forget();
      await project.remove();
    }
  });
}
