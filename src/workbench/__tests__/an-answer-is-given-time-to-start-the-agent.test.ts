/**
 * An answer to a question of a stopped chat starts its agent before it is sent,
 * which takes longer than an ordinary request is given.
 */
import { describe, expect, it } from 'vitest';

import { DEADLINE_MS } from '@/lib/api';
import { deadlineFor } from '@/workbench/use-session';

describe('how long an answer is waited for', () => {
  it('is longer than an ordinary request', () => {
    expect(deadlineFor('question.answer') ?? DEADLINE_MS).toBeGreaterThanOrEqual(60_000);
    expect(deadlineFor('prompt.queue')).toBeUndefined();
  });
});
