/**
 * A watcher's notes in the chat wear a watcher mark, and each note shows
 * the words it is about as a quote, apart from what is wrong with them.
 */
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import type { LookableImage } from '@/workbench/protocol';
import { TranscriptRow } from '@/workbench/transcript-rows';
import type { TranscriptItem } from '@/workbench/use-session';

const MENTIONS: Mentions = { split: (text) => [{ kind: 'text', text }] };
const LOOK = (_image: LookableImage) => {};

/** The message the server sends for two notes (watchers.rs `note_markdown`). */
const TEXT = [
  'Verification guard notes',
  '',
  '<atelier_watcher_notes>',
  '> Builds the staged task tree in the clean copy.',
  '',
  'The staged tree takes files other chats have also edited.',
  '',
  '---',
  '',
  '> A physics step takes about 0.5–2 ms.',
  '',
  "This is not today's step time.",
  '</atelier_watcher_notes>',
].join('\n');

it("draws a watcher's notes with a watcher mark, each quote apart from its objection", () => {
  const item = {
    kind: 'message',
    id: 'm1',
    role: 'user',
    text: TEXT,
    images: [],
    done: true,
    parentId: null,
    from: { kind: 'watcher', label: 'Verification guard notes', watcher: { session: 's', id: 'verification' } },
  } as TranscriptItem;
  render(<TranscriptRow item={item} sessionId="s" mentions={MENTIONS} onLook={LOOK} />);
  const row = screen.getByTestId('automated-message');
  expect(row.getAttribute('data-mark')).toBe('watcher');
  fireEvent.click(screen.getByTestId('automated-message-toggle'));
  const full = screen.getByTestId('automated-message-full');
  const quotes = Array.from(full.querySelectorAll('blockquote')).map((q) => q.textContent?.trim());
  expect(quotes).toEqual(['Builds the staged task tree in the clean copy.', 'A physics step takes about 0.5–2 ms.']);
  const objections = Array.from(full.querySelectorAll('p')).filter((p) => !p.closest('blockquote')).map((p) => p.textContent?.trim());
  expect(objections).toEqual(['The staged tree takes files other chats have also edited.', "This is not today's step time."]);
  expect(full.textContent).not.toContain('atelier_watcher_notes');
});
