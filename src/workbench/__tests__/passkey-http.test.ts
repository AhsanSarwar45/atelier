import { describe, it, expect, vi } from 'vitest';

import { signChallenge } from '@/workbench/root-access/passkey';

describe('signChallenge on http', () => {
  it('explains HTTPS instead of a TypeError', async () => {
    vi.stubGlobal('navigator', {});
    await expect(signChallenge('AAAA')).rejects.toThrow(/Passkeys need HTTPS/);
  });
});
