import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { DependenciesSettings } from '../dependencies-settings';

const requestMock = vi.hoisted(() => vi.fn());
const list = vi.hoisted(() => vi.fn());
const start = vi.hoisted(() => vi.fn());
const skip = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ request: requestMock, providerUpdates: { list, start, skip } }));

const tools = ['git', 'claude', 'codex', 'browser'].map((tool) => ({
  tool, name: tool === 'browser' ? 'Browser' : tool, installUrl: `https://example.test/${tool}`, requiredFor: `${tool} work`, found: true, ok: true, path: `/tools/${tool}`, version: `${tool} 1`, hint: `Install ${tool}`,
}));

type Row = Record<string, unknown>;
function row(over: Row = {}): Row {
  return {
    provider: 'claude', name: 'Claude Code', tool: 'claude', found: true, installed: '1.0.0', latest: '1.1.0',
    updateAvailable: true, skippedVersion: null, error: null, run: { phase: 'idle', version: null, failed: null }, ...over,
  };
}
const codex = (over: Row = {}) => row({
  provider: 'codex', name: 'Codex CLI', tool: 'codex', installed: '0.5.0', latest: '0.5.0', updateAvailable: false, ...over,
});

describe('Provider CLI updates in Dependencies settings', () => {
  beforeEach(() => {
    requestMock.mockReset();
    requestMock.mockImplementation(async (url: string) => {
      if (url === '/api/environment') return new Response(JSON.stringify(tools), { status: 200 });
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    });
    list.mockReset();
    start.mockReset();
    skip.mockReset();
    start.mockResolvedValue({ status: 'started' });
    skip.mockResolvedValue(undefined);
  });

  it('offers the update on the provider CLI row and says the other is up to date', async () => {
    list.mockResolvedValue([row(), codex()]);
    render(<DependenciesSettings />);

    const claude = await screen.findByTestId('provider-update-claude');
    expect(within(claude).getByRole('button', { name: 'Update Claude Code to v1.1.0' })).toBeEnabled();
    expect(claude).toHaveTextContent('v1.0.0');
    expect(await screen.findByTestId('provider-update-codex')).toHaveTextContent('Up to date');
    expect(screen.queryByTestId('provider-update-git')).toBeNull();
  });

  it('runs the update from settings and shows the version it installed', async () => {
    list.mockResolvedValueOnce([row(), codex()]);
    list.mockResolvedValueOnce([row({ run: { phase: 'running', version: null, failed: null } }), codex()]);
    list.mockResolvedValue([row({ installed: '1.1.0', updateAvailable: false, run: { phase: 'done', version: '1.1.0', failed: null } }), codex()]);
    render(<DependenciesSettings />);

    fireEvent.click(await screen.findByRole('button', { name: 'Update Claude Code to v1.1.0' }));
    expect(start).toHaveBeenCalledWith('claude');
    expect(await screen.findByText('Updating Claude Code…')).toBeVisible();
    expect(await screen.findByText(/Claude Code updated to v1\.1\.0/, {}, { timeout: 4000 })).toBeVisible();
  });

  it('checks again on request, skipping the cache', async () => {
    list.mockResolvedValue([row(), codex()]);
    render(<DependenciesSettings />);
    fireEvent.click(await screen.findByRole('button', { name: 'Check for updates' }));
    await waitFor(() => expect(list).toHaveBeenCalledWith(true));
  });

  it('still offers a skipped version, and can stop skipping it', async () => {
    list.mockResolvedValue([row({ skippedVersion: '1.1.0' }), codex()]);
    render(<DependenciesSettings />);
    const claude = await screen.findByTestId('provider-update-claude');
    expect(claude).toHaveTextContent('Skipped v1.1.0');
    expect(within(claude).getByRole('button', { name: 'Update Claude Code to v1.1.0' })).toBeEnabled();
    fireEvent.click(within(claude).getByRole('button', { name: 'Stop skipping Claude Code v1.1.0' }));
    await waitFor(() => expect(skip).toHaveBeenCalledWith('claude', null));
  });

  it('says why the latest version could not be checked, and why an update failed', async () => {
    list.mockResolvedValue([
      row({ latest: null, updateAvailable: false, error: 'Could not reach the npm registry' }),
      codex({ latest: '0.6.0', updateAvailable: true, run: { phase: 'failed', version: null, failed: 'EACCES: permission denied' } }),
    ]);
    render(<DependenciesSettings />);
    expect(await screen.findByText(/Could not reach the npm registry/)).toBeVisible();
    expect(screen.getByText('EACCES: permission denied')).toBeVisible();
  });

  it('leaves the rest of the section working when the update check fails', async () => {
    list.mockRejectedValue(new Error('offline'));
    render(<DependenciesSettings />);
    expect(await screen.findByText('Browser')).toBeVisible();
    expect(screen.queryByTestId('provider-update-claude')).toBeNull();
  });

  it('says when an update waits for the password', async () => {
    list.mockResolvedValue([row({ run: { phase: 'running', version: null, failed: null, waitingForPassword: true } }), codex()]);
    render(<DependenciesSettings />);
    const claude = await screen.findByTestId('provider-update-claude');
    expect(claude).toHaveTextContent('Updating Claude Code…');
    expect(claude).toHaveTextContent('Waiting for your password in the system window');
  });
});
