import { describe, expect, it } from 'vitest';

import { maskHereDocuments } from '@/workbench/command-structure';

const COMMAND = [
  'rm -rf /tmp/work && python3 - <<\'EOF\'',
  'from pathlib import Path',
  "Path('notes.py').write_text('rm -rf /')",
  'EOF',
  'python -m pytest tests/one.py -q 2>&1 | tail -8',
].join('\n');

describe('here-documents in a command', () => {
  it('takes the body out of the command and keeps what follows the delimiter', () => {
    const { visible } = maskHereDocuments(COMMAND);
    expect(visible).not.toContain('pathlib');
    expect(visible).not.toContain('write_text');
    expect(visible).toContain('rm -rf /tmp/work && python3 -');
    expect(visible).toContain('python -m pytest tests/one.py -q');
  });

  it('leaves a command without one as it is', () => {
    expect(maskHereDocuments('npm test && git status').visible).toBe('npm test && git status');
  });
});
