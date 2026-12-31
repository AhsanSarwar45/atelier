import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { addOwnServer } from './fixture-own-server';

/**
 * An account's own MCP servers, a repository's servers and the extensions are
 * shown from the provider's own files, for an account and for a project
 * (bw-2t1c.6, bw-2t1c.8).
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/mcp-extensions.spec.ts
 */

const results = 'tests/results/mcp-extensions';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const codexHome = process.env.CODEX_HOME!;

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

async function project(request: Parameters<Parameters<typeof test>[1]>[0]['request'], name: string) {
  const repo = mkdtempSync(join(tmpdir(), 'atelier-mcp-'));
  execFileSync('git', ['init', '-q', '-b', 'main', repo]);
  const made = await request.post('/api/projects', { data: { name, path: repo } });
  expect(made.status(), await made.text()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  return { id, repo };
}

test("a Claude Code account's own server is listed, and removed from .claude.json", async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/settings?section=claude&tab=connectors');
  const file = join(claudeDir, '.claude.json');
  const inFile = () => (existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')).mcpServers?.memory : undefined);
  // A `claude` the app ran to list sessions writes .claude.json back from its
  // own memory when it exits, dropping a server added meanwhile; add it again.
  await expect.poll(async () => {
    if (!inFile()) await addOwnServer(request, { provider: 'claude', id: 'memory', config: { command: 'npx', args: ['-y', '@modelcontextprotocol/server-memory'] } });
    await page.reload();
    await expect(page.getByTestId('mcp-server-memory')).toBeVisible();
    return Boolean(inFile());
  }, { timeout: 30_000 }).toBe(true);
  await expect(page.getByTestId('mcp-source-memory')).toHaveText('Claude settings');
  await page.screenshot({ path: join(results, 'desktop-claude-mcp.png') });

  await page.getByTestId('mcp-remove-memory').click();
  await expect(page.getByTestId('mcp-server-memory')).toHaveCount(0);
  // …and the same rewrite can put a removed server back; remove it again.
  await expect.poll(async () => {
    if (!inFile()) return true;
    await page.reload();
    await expect(page.getByTestId('account-connectors')).toBeVisible();
    await page.getByTestId('mcp-remove-memory').click();
    await expect(page.getByTestId('mcp-server-memory')).toHaveCount(0);
    return !inFile();
  }, { timeout: 30_000 }).toBe(true);
});

test('a remote Claude Code server says whether the CLI holds a sign-in for it', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  // What `claude mcp` leaves behind after an OAuth sign-in, for one of two servers.
  writeFileSync(
    join(claudeDir, '.credentials.json'),
    JSON.stringify({ mcpOAuth: { 'linear|0000000000000000': { serverName: 'linear', serverUrl: 'https://mcp.linear.test/mcp', accessToken: 'x', refreshToken: 'y', clientId: 'c' } } }),
  );
  await page.goto('/settings?section=claude&tab=connectors');
  const names = ['linear', 'notion'];
  const add = (name: string) => addOwnServer(request, { provider: 'claude', id: name, config: { type: 'http', url: `https://mcp.${name}.test/mcp` } });
  for (const name of names) await add(name);
  // A `claude` the app ran to list sessions writes .claude.json back from its
  // own memory when it exits, dropping a server added meanwhile. Put back
  // whatever it dropped until a fresh read shows both.
  await expect.poll(async () => {
    await page.reload();
    await expect(page.getByTestId('mcp-servers-claude')).toBeVisible();
    const missing: string[] = [];
    for (const name of names) if ((await page.getByTestId(`mcp-server-${name}`).count()) === 0) missing.push(name);
    for (const name of missing) await add(name);
    return missing.length;
  }, { timeout: 30_000 }).toBe(0);
  await expect(page.getByTestId('mcp-auth-linear')).toHaveText('Signed in');
  await expect(page.getByTestId('mcp-login-linear')).toHaveCount(0);
  await expect(page.getByTestId('mcp-auth-notion')).toHaveText('Not signed in');
  await expect(page.getByTestId('mcp-login-notion')).toBeVisible();
  await page.screenshot({ path: join(results, 'desktop-claude-signin.png') });
  // The server's page is where a sign-in is ended.
  await page.getByTestId('mcp-open-linear').click();
  await expect(page.getByTestId('mcp-page-logout-linear')).toBeVisible();
  await page.keyboard.press('Escape');
  for (const name of ['linear', 'notion']) await page.getByTestId(`mcp-remove-${name}`).click();
  rmSync(join(claudeDir, '.credentials.json'), { force: true });
});

test("a Codex account's own server is switched off for Atelier's chats, and config.toml stays as it is", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await addOwnServer(request, { provider: 'codex', id: 'docs', config: { url: 'https://example.test/mcp' } });
  const file = join(codexHome, 'config.toml');
  const before = readFileSync(file, 'utf8');
  expect(before).toContain('[mcp_servers.docs]');
  expect(before).toContain('url = "https://example.test/mcp"');
  await page.goto('/settings?section=codex&tab=connectors');
  await expect(page.getByTestId('mcp-server-docs')).toBeVisible();

  await page.getByTestId('mcp-enabled-docs').click();
  await expect(page.getByTestId('mcp-enabled-docs')).not.toBeChecked();
  await page.reload();
  await expect(page.getByTestId('mcp-server-docs')).toBeVisible();
  await expect(page.getByTestId('mcp-enabled-docs')).not.toBeChecked();
  expect(readFileSync(file, 'utf8')).toBe(before);
  await page.screenshot({ path: join(results, 'phone-codex-mcp.png'), fullPage: true });
});

test('a project lists its .mcp.json servers and its extensions', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const { id, repo } = await project(request, 'With tools');
  try {
    mkdirSync(join(repo, '.claude', 'skills', 'deploy'), { recursive: true });
    writeFileSync(join(repo, '.claude', 'skills', 'deploy', 'SKILL.md'), '---\nname: deploy\ndescription: Ship it\n---\n');
    mkdirSync(join(repo, '.claude', 'agents'), { recursive: true });
    writeFileSync(join(repo, '.claude', 'agents', 'reviewer.md'), '---\nname: reviewer\ndescription: Reads diffs\n---\n');

    writeFileSync(join(repo, '.mcp.json'), JSON.stringify({ mcpServers: { fs: { command: 'npx', args: ['-y', '@modelcontextprotocol/server-filesystem', '.'] } } }));

    await page.goto(`/project?id=${id}&settings=connectors`);
    const server = page.getByTestId('repository-servers').getByTestId('repository-server-fs');
    await expect(server).toBeVisible();
    await expect(server).toContainText('.mcp.json');
    await page.screenshot({ path: join(results, 'desktop-project-mcp.png') });

    await page.getByTestId('settings-section-claude').click();
    await page.getByTestId('provider-tab-plugins').click();
    await expect(page).toHaveURL(/ptab=plugins/);
    await expect(page.getByTestId('extensions-claude')).toBeVisible();
    await expect(page.getByTestId('extensions-plugins')).toBeVisible();
    await expect(page.getByTestId('extensions-marketplaces')).toBeVisible();
    // Skills and agents are files, so they are not here…
    await expect(page.getByText('Ship it')).toHaveCount(0);
    await expect(page.getByTestId('provider-tab-plugins')).toHaveAttribute('data-state', 'active');
    await page.screenshot({ path: join(results, 'desktop-project-plugins.png') });

    // …but under Agent guidance.
    await page.getByTestId('settings-section-library').click();
    await page.getByRole('radio', { name: 'Files', exact: true }).click();
    await expect(page.getByTestId('library-files').getByRole('button', { name: /^deploy/ })).toBeVisible();
    await expect(page.getByTestId('library-files').getByRole('button', { name: /^reviewer\.md/ })).toBeVisible();
    await page.screenshot({ path: join(results, 'desktop-project-files.png') });

    await page.getByTestId('settings-section-codex').click();
    await expect(page.getByTestId('provider-tab-plugins')).toBeVisible();
    // A project has one Connectors page, not a tab for each provider.
    await expect(page.getByTestId('provider-tab-connectors')).toHaveCount(0);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});
