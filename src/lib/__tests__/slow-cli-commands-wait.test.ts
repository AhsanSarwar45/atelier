import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { sendCommand } from '@/workbench/use-session';

/**
 * Installing or removing a plugin or a marketplace runs the provider's own
 * CLI, which may clone a repository first, and a sign-in waits for the CLI to
 * print the page to open. Those answer well after the ten seconds an ordinary
 * request gets, so they keep waiting; a plain read still gives up at ten
 * seconds. The server is the only boundary stubbed: here it never answers.
 */

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms: number) => {
    const controller = new AbortController();
    setTimeout(() => controller.abort(new DOMException('The operation timed out.', 'TimeoutError')), ms);
    return controller.signal;
  });
  vi.stubGlobal('fetch', vi.fn((_url: string, init?: RequestInit) => new Promise((_resolve, reject) => {
    init?.signal?.addEventListener('abort', () => reject(init.signal!.reason));
  })));
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function after(command: Parameters<typeof sendCommand>[0], ms: number) {
  let outcome: 'pending' | 'answered' | Error = 'pending';
  sendCommand(command).then(() => { outcome = 'answered'; }, (e: Error) => { outcome = e; });
  await vi.advanceTimersByTimeAsync(ms);
  return outcome;
}

describe('commands that run a provider CLI', () => {
  const slow = [
    { type: 'plugin.install', provider: 'claude', scope: 'account', id: 'a@b' },
    { type: 'plugin.uninstall', provider: 'claude', scope: 'account', id: 'a@b' },
    { type: 'plugin.set-enabled', provider: 'claude', scope: 'account', id: 'a@b', enabled: true },
    { type: 'plugin.install-from-catalogue', provider: 'claude', scope: 'account', id: 'a@b' },
    { type: 'marketplace.add', provider: 'claude', scope: 'account', source: 'o/r' },
    { type: 'marketplace.remove', provider: 'claude', scope: 'account', name: 'm' },
    { type: 'mcp.login', provider: 'claude', scope: 'account', id: 'plugin:a:b' },
    { type: 'mcp.login.code', provider: 'claude', scope: 'account', id: 'plugin:a:b', code: 'c' },
  ] as unknown as Parameters<typeof sendCommand>[0][];

  for (const command of slow) {
    it(`${command.type} is still waiting after a minute`, async () => {
      expect(await after(command, 60_000)).toBe('pending');
    });
  }

  it('a plain read still gives up at ten seconds', async () => {
    const outcome = await after({ type: 'sudo.status', id: 'g1' }, 11_000);
    expect(outcome).toBeInstanceOf(Error);
  });
});
