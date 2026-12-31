import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { localServer } from './fixture-own-server';

/**
 * The servers of a repository are shown as the chats there get them, and one
 * that Claude's own settings switch off is switched on for real (bw-yv9bi.1).
 *
 * The answer to Claude's own prompt is in the repository, and the folder's trust,
 * without which Claude ignores an approval, is in the account's `.claude.json`.
 * The switch on the project's Connectors page changes both. Switched off again,
 * the server is off for Atelier's chats, and Claude's own files stay.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/mcp-project-account.spec.ts
 */

const results = 'tests/results/mcp-project-account';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const SERVER = 'repo-tools';

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

const read = (file: string) => (existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')) : {});

test('a server of the repository that Claude rejects is switched on, and Claude loads it', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const repo = mkdtempSync(join(tmpdir(), 'atelier-mcp-account-'));
  try {
    execFileSync('git', ['init', '-q', '-b', 'main', repo]);
    writeFileSync(join(repo, '.mcp.json'), JSON.stringify({ mcpServers: { [SERVER]: localServer(SERVER) } }));
    // The answer No to Claude's own prompt, in a folder the account has not trusted.
    mkdirSync(join(repo, '.claude'), { recursive: true });
    const answers = join(repo, '.claude', 'settings.local.json');
    writeFileSync(answers, JSON.stringify({ disabledMcpjsonServers: [SERVER] }));
    const add = await request.post('/api/projects', { data: { name: 'Tools here', path: repo } });
    expect(add.status(), await add.text()).toBe(201);
    const { id } = (await add.json()) as { id: string };

    // One row for the server, with the file it is in, and off.
    await page.goto(`/project?id=${id}&settings=connectors`);
    const row = page.getByTestId(`repository-server-${SERVER}`);
    await expect(row).toHaveCount(1);
    await expect(row).toContainText('.mcp.json');
    const on = page.getByTestId(`repository-switch-${SERVER}`);
    await expect(on).not.toBeChecked();
    await page.screenshot({ path: join(results, 'before-approve.png') });

    // Switched on, it is approved, and the account trusts the folder.
    await on.click();
    await expect(on).toBeChecked();
    await expect.poll(() => read(answers)).toMatchObject({ enabledMcpjsonServers: [SERVER], disabledMcpjsonServers: [] });
    await expect.poll(() => read(join(claudeDir, '.claude.json')).projects?.[repo]?.hasTrustDialogAccepted).toBe(true);
    await page.reload();
    await expect(on).toBeChecked();
    await page.screenshot({ path: join(results, 'after-approve.png') });

    // Claude itself now loads it instead of waiting for approval.
    const listed = execFileSync('claude', ['mcp', 'list'], { cwd: repo, env: { ...process.env, CLAUDE_CONFIG_DIR: claudeDir }, encoding: 'utf8', timeout: 90_000 });
    expect(listed).toMatch(new RegExp(`^${SERVER}: `, 'm'));
    expect(listed).not.toMatch(new RegExp(`${SERVER}:.*(Pending approval|Rejected)`));

    // Switched off, it is off for Atelier's chats alone: the answer in the repository stays.
    await on.click();
    await expect(on).not.toBeChecked();
    await page.reload();
    await expect(on).not.toBeChecked();
    expect(read(answers).enabledMcpjsonServers).toEqual([SERVER]);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});
