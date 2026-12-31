import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const sendCommand = vi.fn();
vi.mock('@/workbench/use-session', () => ({ sendCommand: (...args: unknown[]) => sendCommand(...args) }));

const systemWork = { id: 'system', provider: 'claude', name: 'Work', system: true };
const home = { id: 'home', provider: 'claude', name: 'Home', system: false };
const standing = {
  system: { signedIn: true, account: 'work@example.com', plan: 'max', how: null, unknown: null },
  home: { signedIn: false, account: null, plan: null, how: null, unknown: null },
};

beforeEach(() => {
  sendCommand.mockReset().mockImplementation(async (body: { type: string; provider?: string }) => {
    if (body.type === 'profiles.list') {
      return {
        profiles:
          body.provider === 'claude'
            ? [systemWork, home]
            : [{ id: 'system', provider: body.provider, name: 'System', system: true }],
      };
    }
    if (body.type === 'profiles.standing') return { standing };
    return {};
  });
  vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ provider: null, profiles: {}, migrated: true }), { status: 200 }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('a renamed system account', () => {
  it('shows the system marker in brackets, and stays undeletable', async () => {
    const { AccountsSettings } = await import('@/workbench/accounts-settings');
    render(<AccountsSettings />);
    const row = await screen.findByTestId('account-claude-system');
    expect(row).toHaveTextContent('Work (System)');
    expect(row).not.toHaveTextContent('Work (System) (System)');
    await waitFor(() => expect(screen.getByTestId('account-codex-system')).toHaveTextContent('System'));
    expect(screen.getByTestId('account-codex-system')).not.toHaveTextContent('System (System)');
    expect(screen.queryByTestId('account-remove-claude-system')).toBeNull();
    expect(screen.getByRole('button', { name: 'Rename Work (System)' })).toBeTruthy();
  });

  it('keeps (System) out of the rename field and submits the typed name with Enter', async () => {
    const { AccountsSettings } = await import('@/workbench/accounts-settings');
    render(<AccountsSettings />);
    fireEvent.click(await screen.findByTestId('account-rename-claude-system'));
    const input = screen.getByTestId<HTMLInputElement>('account-rename-input-claude-system');
    expect(input.value).toBe('Work');
    fireEvent.change(input, { target: { value: 'Daily' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() =>
      expect(sendCommand).toHaveBeenCalledWith({
        type: 'profile.rename',
        provider: 'claude',
        profileId: 'system',
        name: 'Daily',
      }),
    );
  });

  it('shows the marker in an account picker too', async () => {
    const { AccountPicker } = await import('@/components/settings/account-picker');
    render(<AccountPicker provider="claude" profiles={[systemWork, home]} value="system" onChange={() => {}} />);
    const trigger = await screen.findByTestId('account-picker-claude');
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    fireEvent.keyDown(trigger, { key: 'Enter' });
    const options = await screen.findAllByRole('option');
    expect(options.map((option) => option.textContent)).toContain('Work (System)');
  });

  it('uses the shared panel, button and input components', async () => {
    const { AccountsSettings } = await import('@/workbench/accounts-settings');
    render(<AccountsSettings />);
    const row = await screen.findByTestId('account-claude-system');
    expect(row.closest('[data-slot="panel"]')).toBeTruthy();
    expect(row.querySelector('button[data-slot="button"]')).toBeTruthy();
    fireEvent.click(await screen.findByTestId('account-rename-claude-system'));
    expect(screen.getByTestId('account-rename-input-claude-system').tagName).toBe('INPUT');
  });
});
