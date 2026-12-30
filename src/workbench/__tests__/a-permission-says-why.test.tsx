// An agent that says why it needs a permission is quoted on the card, live and in a reopened chat.
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { AskAnswers } from '@/workbench/decisions';
import { EMPTY, foldAll, reduce, type TranscriptAsk } from '@/workbench/fold';
import type { WbpEvent } from '@/workbench/protocol';

const WHY = 'The file is outside the project.';
const asked = {
  type: 'ask.permission', sessionId: 'chat', seq: 1, at: '2026-12-30T00:00:00Z', askId: 'ask',
  toolName: 'echo out >> /tmp/out.txt', title: 'echo out >> /tmp/out.txt', input: {}, reason: WHY,
  options: [{ id: 'allow', label: 'Allow once', kind: 'allow_once' }],
} as WbpEvent;

describe('the reason of a permission request', () => {
  it.each([['live', () => reduce(EMPTY, asked)], ['reopened', () => foldAll([asked])]])('is on the card of a %s chat', (_, view) => {
    render(<AskAnswers ask={view().items[0] as TranscriptAsk} sessionId="chat" />);
    expect(screen.getByTestId('permission-card')).toHaveTextContent(WHY);
  });
});
