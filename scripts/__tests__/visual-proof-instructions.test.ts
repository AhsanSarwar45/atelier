import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

// Wrapping is layout, not policy: match with whitespace collapsed.
const policy = readFileSync('machinery/skills/atelier/SKILL.md', 'utf8').replace(/\s+/g, ' ');
// The full storage story is read on demand; every session keeps the prohibition.
const reference = readFileSync('machinery/skills/atelier-reference/SKILL.md', 'utf8').replace(/\s+/g, ' ');

describe('visual proof instructions', () => {
  it('requires comparisons for changes and an image for new visuals', () => {
    expect(policy).toMatch(/visible change: capture before editing and after, and show both with `atelier tool present compare`/i);
    expect(policy).toMatch(/new visual: `atelier tool present image`/i);
  });

  it('uses the validated durable image commands for visual proof', () => {
    expect(policy).toContain('atelier tool present image');
    expect(policy).toContain('atelier tool present compare');
    expect(reference).toMatch(/content-addressed storage/i);
    expect(reference).toMatch(/remains available after reload/i);
  });

  it('leaves durable persistence entirely to the running Atelier app', () => {
    expect(reference).toMatch(/project or a temporary directory/i);
    expect(reference).toMatch(/uploads its bytes to the running Atelier app/i);
    expect(policy).toMatch(/never.+write to `ATELIER_DATA_DIR` or `presentation-media`, or request filesystem permissions/i);
  });
});
