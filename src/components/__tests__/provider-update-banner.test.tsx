import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { ProviderUpdateBanner } from '../provider-update-banner';

const list = vi.hoisted(() => vi.fn());
const start = vi.hoisted(() => vi.fn());
const skip = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({
  providerUpdates: { list, start, skip },
}));

const feed = vi.hoisted(() => ({ tell: new Set<(said: unknown) => void>() }));
vi.mock('@/workbench/live-wire', () => ({
  onChanges: (tell: (said: unknown) => void) => {
    feed.tell.add(tell);
    return () => feed.tell.delete(tell);
  },
}));

type Row = Record<string, unknown>;

/** One provider CLI as the server reports it. */
function row(over: Row = {}): Row {
  return {
    provider: 'claude',
    name: 'Claude Code',
    tool: 'claude',
    found: true,
    installed: '1.0.0',
    latest: '1.1.0',
    updateAvailable: true,
    skippedVersion: null,
    error: null,
    run: { phase: 'idle', version: null, failed: null },
    ...over,
  };
}

const codexCurrent = row({
  provider: 'codex', name: 'Codex CLI', tool: 'codex', installed: '0.5.0', latest: '0.5.0', updateAvailable: false,
});

describe('ProviderUpdateBanner', () => {
  beforeEach(() => {
    list.mockReset();
    start.mockReset();
    skip.mockReset();
    start.mockResolvedValue({ status: 'started' });
    skip.mockResolvedValue(undefined);
  });

  it('names each provider CLI with an update, and only those', async () => {
    list.mockResolvedValue([row(), codexCurrent]);
    render(<ProviderUpdateBanner />);

    const notice = await screen.findByTestId('provider-update-banner');
    expect(notice).toHaveTextContent('Claude Code update available');
    expect(notice).toHaveTextContent('v1.1.0');
    expect(notice).toHaveTextContent('You’re running v1.0.0');
    expect(notice).not.toHaveTextContent('Codex CLI');
    expect(screen.getByRole('link', { name: /Details/ })).toHaveAttribute('href', '/settings?section=updates&find=Provider%20CLIs');
  });

  it('shows nothing when every provider CLI is up to date, or the check fails', async () => {
    list.mockResolvedValue([codexCurrent]);
    const { unmount } = render(<ProviderUpdateBanner />);
    await waitFor(() => expect(list).toHaveBeenCalled());
    expect(screen.queryByTestId('provider-update-banner')).toBeNull();
    unmount();

    list.mockRejectedValue(new Error('offline'));
    render(<ProviderUpdateBanner />);
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    expect(screen.queryByTestId('provider-update-banner')).toBeNull();
  });

  it('stops offering an update that was made in another window or a terminal', async () => {
    list.mockResolvedValue([row()]);
    const { unmount } = render(<ProviderUpdateBanner />);
    await screen.findByTestId('provider-update-banner');

    list.mockResolvedValue([row({ installed: '1.1.0', updateAvailable: false })]);
    feed.tell.forEach((tell) => tell({ rev: 2, changed: [{ kind: 'models', key: 'claude' }] }));
    await waitFor(() => expect(screen.queryByTestId('provider-update-banner')).toBeNull());
    unmount();
    expect(feed.tell.size).toBe(0);
  });

  it('stays quiet about a version the user skipped', async () => {
    list.mockResolvedValue([row({ skippedVersion: '1.1.0' })]);
    render(<ProviderUpdateBanner />);
    await waitFor(() => expect(list).toHaveBeenCalled());
    expect(screen.queryByTestId('provider-update-banner')).toBeNull();
  });

  it('updates the provider CLI, shows the run, then says which version it installed', async () => {
    list.mockResolvedValueOnce([row()]);
    list.mockResolvedValueOnce([row({ run: { phase: 'running', version: null, failed: null } })]);
    list.mockResolvedValue([row({ installed: '1.1.0', updateAvailable: false, run: { phase: 'done', version: '1.1.0', failed: null } })]);
    render(<ProviderUpdateBanner />);

    fireEvent.click(await screen.findByRole('button', { name: 'Update Claude Code' }));
    expect(start).toHaveBeenCalledWith('claude');
    expect(await screen.findByText('Updating Claude Code…')).toBeVisible();
    expect(await screen.findByText(/Claude Code updated to v1\.1\.0/, {}, { timeout: 4000 })).toBeVisible();
  });

  it('says why an update failed and offers it again', async () => {
    list.mockResolvedValueOnce([row()]);
    list.mockResolvedValue([row({ run: { phase: 'failed', version: null, failed: 'EACCES: permission denied' } })]);
    render(<ProviderUpdateBanner />);

    fireEvent.click(await screen.findByRole('button', { name: 'Update Claude Code' }));
    expect(await screen.findByText('EACCES: permission denied', {}, { timeout: 4000 })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Try updating Claude Code again' })).toBeEnabled();
  });

  it('says so when the server refuses to start the update', async () => {
    list.mockResolvedValue([row()]);
    start.mockRejectedValue(new Error('An update of Claude Code is already running'));
    render(<ProviderUpdateBanner />);

    fireEvent.click(await screen.findByRole('button', { name: 'Update Claude Code' }));
    expect(await screen.findByText('An update of Claude Code is already running')).toBeVisible();
  });

  it('skips a version for that provider only', async () => {
    list.mockResolvedValue([row(), row({ provider: 'codex', name: 'Codex CLI', tool: 'codex', installed: '0.5.0', latest: '0.6.0' })]);
    render(<ProviderUpdateBanner />);

    fireEvent.click(await screen.findByRole('button', { name: 'Skip Claude Code v1.1.0' }));
    await waitFor(() => expect(skip).toHaveBeenCalledWith('claude', '1.1.0'));
    await waitFor(() => expect(screen.getByTestId('provider-update-banner')).not.toHaveTextContent('Claude Code'));
    expect(screen.getByTestId('provider-update-banner')).toHaveTextContent('Codex CLI update available');
  });

  it('can be dismissed for this page', async () => {
    list.mockResolvedValue([row()]);
    render(<ProviderUpdateBanner />);
    fireEvent.click(await screen.findByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByTestId('provider-update-banner')).toBeNull();
  });

  it('keeps a long version string and name inside the notice', async () => {
    const long = '1.1.0-beta.20261226.abcdef0123456789abcdef0123456789';
    list.mockResolvedValue([row({ latest: long })]);
    render(<ProviderUpdateBanner />);
    const version = await screen.findByText(`v${long}`);
    expect(version.className).toMatch(/break-all|break-words/);
  });

  it('says when an update waits for the password', async () => {
    list.mockResolvedValue([row({ run: { phase: 'running', version: null, failed: null, waitingForPassword: true } })]);
    render(<ProviderUpdateBanner />);
    const notice = await screen.findByTestId('provider-update-banner');
    expect(notice).toHaveTextContent('Updating Claude Code…');
    expect(notice).toHaveTextContent('Waiting for your password in the system window');
  });
});
