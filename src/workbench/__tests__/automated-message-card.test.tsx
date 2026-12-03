/**
 * An unfolded automated message is an outlined card that shows what was
 * sent, not the raw text the agent was given: no `<atelier_…>` tags, no
 * repeated label line. A message from another chat names that chat as a
 * reference and shows its message ID in a footer, without the reply
 * command written for the agent.
 */
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import type { LookableImage } from '@/workbench/protocol';
import { TranscriptRow } from '@/workbench/transcript-rows';
import type { TranscriptItem } from '@/workbench/use-session';

const MENTIONS: Mentions = {
  split: (text) => [{ kind: 'text', text }],
  reference: (kind, id) => <span data-testid="reference">{`${kind}:${id}`}</span>,
};
const LOOK = (_image: LookableImage) => {};
const said = (text: string, from?: { kind: string; label: string }): TranscriptItem =>
  ({ kind: 'message', id: 'm-user', role: 'user', text, images: [], done: true, parentId: null, from }) as TranscriptItem;
const unfold = (item: TranscriptItem) => {
  render(<TranscriptRow item={item} sessionId="s" mentions={MENTIONS} onLook={LOOK} />);
  fireEvent.click(screen.getByTestId('automated-message-toggle'));
  return screen.getByTestId('automated-message-full');
};

const SENDER = '4637e22f-4688-430f-8b1a-7980059e6fae';
const chatMessage = (replying = '') =>
  [
    'Message from chat "auth rename"',
    '',
    '<atelier_chat_message>',
    `From chat "auth rename" (${SENDER}), message m-48838aee${replying}:`,
    '',
    'I renamed login() to sign_in() in src/auth.ts.',
    '',
    `Reply with: atelier tool chat send ${SENDER} --reply-to m-48838aee`,
    '</atelier_chat_message>',
  ].join('\n');

describe('automated message card', () => {
  it('shows a chat message without its tags, label line or reply command', () => {
    const card = unfold(said(chatMessage(), { kind: 'chat', label: 'Message from chat "auth rename"' }));
    const text = card.textContent ?? '';
    expect(text).toContain('I renamed login() to sign_in() in src/auth.ts.');
    expect(text).not.toContain('<atelier_');
    expect(text).not.toContain('Message from chat');
    expect(text).not.toContain('Reply with:');
    expect(text).not.toContain('atelier tool chat send');
  });

  it('names the sending chat as a reference and shows the message ID in a footer', () => {
    const card = unfold(said(chatMessage(', replying to m-11112222'), { kind: 'chat', label: 'Reply from chat "auth rename"' }));
    expect(card.querySelector('[data-testid="reference"]')?.textContent).toBe(`chat:${SENDER}`);
    const meta = card.querySelector('[data-testid="automated-message-meta"]');
    expect(meta?.textContent).toContain('m-48838aee');
    expect(meta?.textContent).toContain('m-11112222');
  });

  it('strips the tags of any Atelier block, such as a worker report', () => {
    const card = unfold(
      said('Worker "fix login" finished\n\n<atelier_worker_report>\nThe login test passes now.\n</atelier_worker_report>', {
        kind: 'worker',
        label: 'Worker "fix login" finished',
      }),
    );
    expect(card.textContent).toContain('The login test passes now.');
    expect(card.textContent).not.toContain('atelier_worker_report');
    expect(card.textContent).not.toContain('Worker "fix login" finished');
  });

  it('shows a message with no blocks as it is, and keeps a long unbroken word inside the card', () => {
    const long = 'x'.repeat(400);
    const card = unfold(said(`Plain stage prompt.\n\n${long}`, { kind: 'workflow', label: 'Workflow stage: Implement' }));
    expect(card.textContent).toContain('Plain stage prompt.');
    expect(card.textContent).toContain(long);
    expect(card.className).toMatch(/break-words|\[overflow-wrap:anywhere\]/);
    expect(card.className).toMatch(/\bborder\b/);
  });
});
