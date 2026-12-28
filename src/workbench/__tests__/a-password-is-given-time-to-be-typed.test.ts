/**
 * A sign-in and a sign-out may first ask the user to unlock the system keyring.
 * The server gives them two minutes for that, longer than an ordinary request
 * is given.
 */
import { describe, expect, it } from 'vitest';

import { DEADLINE_MS } from '@/lib/api';
import { deadlineFor } from '@/workbench/use-session';

const UNLOCK_MS = 2 * 60_000;

describe('how long a password is waited for', () => {
  it.each(['profile.signin.start', 'provider.logout'] as const)('is longer for %s than the user has to unlock the keyring', (command) => {
    expect(deadlineFor(command) ?? DEADLINE_MS).toBeGreaterThan(UNLOCK_MS);
  });
});
