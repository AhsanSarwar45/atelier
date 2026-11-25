import { describe, expect, it } from 'vitest';
import { whyEffortCannotBeDefault } from '../effort-default';

// Claude keeps Max and Ultracode for one session only: neither can be saved as
// the account's default effort, so the picker's star is off for both, with the
// reason shown in its place.
describe('which efforts can be saved as the default', () => {
  it('refuses Claude Ultracode and Max, naming why', () => {
    expect(whyEffortCannotBeDefault('claude', 'ultracode')).toMatch(/Ultracode/);
    expect(whyEffortCannotBeDefault('claude', 'max')).toMatch(/Max/);
  });

  it('allows every other Claude level, and every level of other providers', () => {
    for (const level of ['low', 'medium', 'high', 'xhigh']) expect(whyEffortCannotBeDefault('claude', level)).toBeNull();
    expect(whyEffortCannotBeDefault('codex', 'xhigh')).toBeNull();
    expect(whyEffortCannotBeDefault('codex', 'ultracode')).toBeNull();
  });
});
