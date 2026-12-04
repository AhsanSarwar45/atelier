import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { sendCommand } from '@/workbench/use-session';

/**
 * Turning root access on, and adding a passkey without a code, both open the
 * system's password window and answer only once the user has typed their
 * password. A person takes longer than the ten seconds an ordinary request
 * gets, so those two commands must keep waiting; everything else still
 * gives up at ten seconds. The server is the only boundary stubbed: here it
 * never answers.
 */

beforeEach(() => {
  vi.useFakeTimers();
  // The browser's own timeout clock, run on the test's clock.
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

/** Whether the command has settled after `ms` of waiting, and how. */
async function after(command: Parameters<typeof sendCommand>[0], ms: number) {
  let outcome: 'pending' | 'answered' | Error = 'pending';
  sendCommand(command).then(() => { outcome = 'answered'; }, (e: Error) => { outcome = e; });
  await vi.advanceTimersByTimeAsync(ms);
  return outcome;
}

describe('commands that wait for the password window', () => {
  it('turning root access on is still waiting after a minute', async () => {
    expect(await after({ type: 'sudo.setup' }, 60_000)).toBe('pending');
  });

  it('adding a passkey without a code is still waiting after a minute', async () => {
    expect(await after({ type: 'sudo.enroll', credentialId: 'c', publicKey: 'k' }, 60_000)).toBe('pending');
  });

  it('an ordinary command still gives up at ten seconds', async () => {
    const outcome = await after({ type: 'sudo.status', id: 'g1' }, 11_000);
    expect(outcome).toBeInstanceOf(Error);
    expect((outcome as unknown as Error).message).toMatch(/no response from the app in 10s/);
  });
});
