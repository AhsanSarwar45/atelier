/**
 * Selecting and copying a message on a phone.
 *
 * A long press belongs to the browser: it selects a word and draws the handles
 * that extend the selection. The message menu opens from a button instead, and
 * reads the selection when the button is pressed. Text copied on a phone
 * carries each link's address in the plain text as well as in the HTML, for an
 * app that pastes only plain text.
 */
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import type { TranscriptItem } from '@/workbench/fold';
import { TranscriptRow } from '@/workbench/transcript-rows';

const PLAINLY: Mentions = { split: (text) => [{ kind: 'text', text }] };
const URL_2321 = 'https://linear.app/wq/issue/KEY-2321';

const draw = (text: string, extra: Partial<TranscriptItem> = {}) => {
  const item = { kind: 'message', id: 'reply', role: 'assistant', text, images: [], done: true, parentId: null, ...extra } as TranscriptItem;
  return render(<TranscriptRow item={item} sessionId="chat-1" mentions={PLAINLY} onLook={() => {}} />);
};

/** The clipboard of a page opened over plain http: no API, only the copy event. */
let clipboard: Record<string, string> = {};
const clipboardData = { setData: (type: string, data: string) => { clipboard[type] = data; } };

beforeEach(() => {
  clipboard = {};
  Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true });
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('pointer: coarse'), media: query, onchange: null,
    addEventListener: () => {}, removeEventListener: () => {}, addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
  }));
  document.execCommand = vi.fn(() => {
    const event = new Event('copy', { bubbles: true, cancelable: true });
    Object.defineProperty(event, 'clipboardData', { value: clipboardData });
    document.dispatchEvent(event);
    return true;
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  window.getSelection()?.removeAllRanges();
});

const select = (from: Node, start: number, to: Node, end: number) => {
  const range = document.createRange();
  range.setStart(from, start);
  range.setEnd(to, end);
  window.getSelection()!.removeAllRanges();
  window.getSelection()!.addRange(range);
};

const openMenu = async () => {
  const button = screen.getByRole('button', { name: 'Message actions' });
  fireEvent.pointerDown(button, { pointerType: 'touch', button: 0 });
  fireEvent.pointerUp(button, { pointerType: 'touch', button: 0 });
  fireEvent.click(button);
  await screen.findByTestId('message-menu');
};

describe('selecting', () => {
  it('leaves a long press to the browser', () => {
    vi.useFakeTimers();
    draw('first words then more');
    const words = screen.getByText(/first words/);
    fireEvent.pointerDown(words, { pointerType: 'touch', clientX: 20, clientY: 20 });
    act(() => void vi.advanceTimersByTime(600));
    const allowed = fireEvent.contextMenu(words, { clientX: 20, clientY: 20 });
    expect(screen.queryByTestId('message-menu')).toBeNull();
    expect(allowed).toBe(true);
  });

  it('copies the selection as it is when the menu opens, not its first word', async () => {
    draw('first words then more');
    const words = screen.getByText(/first words/).firstChild!;
    select(words, 0, words, 'first'.length);
    fireEvent.pointerDown(words.parentElement!, { pointerType: 'touch', clientX: 20, clientY: 20 });
    select(words, 0, words, 'first words then'.length);
    await openMenu();
    fireEvent.click(screen.getByTestId('message-menu-copy-selection'));
    await waitFor(() => expect(clipboard['text/plain']).toBe('first words then'));
  });
});

describe('links', () => {
  it('Copy message keeps each address in the text and the HTML', async () => {
    draw(`Finish [KEY-2321](${URL_2321}) and see https://example.com/notes`);
    await openMenu();
    fireEvent.click(screen.getByTestId('message-menu-copy'));
    await waitFor(() => expect(clipboard['text/html']).toContain(`<a href="${URL_2321}">KEY-2321</a>`));
    // An address written out is not repeated.
    expect(clipboard['text/plain']).toBe(`Finish KEY-2321 (${URL_2321}) and see https://example.com/notes`);
  });

  it('the browser’s own Copy keeps each address in the text and the HTML', () => {
    draw(`Finish [KEY-2321](${URL_2321}) today`);
    const paragraph = screen.getByText(/today/);
    select(paragraph, 0, paragraph, paragraph.childNodes.length);
    fireEvent.copy(paragraph, { clipboardData });
    expect(clipboard['text/plain']).toBe(`Finish KEY-2321 (${URL_2321}) today`);
    expect(clipboard['text/html']).toContain(`<a href="${URL_2321}">`);
  });
});

describe('what a copy keeps', () => {
  it('keeps the lines of selected code that names a file', async () => {
    const path = { split: (text: string) => text.split(/(@src\/a\.ts)/).filter(Boolean).map((part) => (
      part === '@src/a.ts' ? { kind: 'path', absolute: '/home/u/src/a.ts', raw: part, line: null, endLine: null } : { kind: 'text', text: part }
    )) } as unknown as Mentions;
    const item = { kind: 'message', id: 'reply', role: 'assistant', text: '```\nfirst line\nopen @src/a.ts\nlast line\n```', images: [], done: true, parentId: null } as TranscriptItem;
    render(<TranscriptRow item={item} sessionId="chat-1" mentions={path} onLook={() => {}} />);
    const code = document.querySelector('pre code')!;
    select(code, 0, code, code.childNodes.length);
    fireEvent.copy(code, { clipboardData });
    expect(clipboard['text/plain']).toBe('first line\nopen @src/a.ts\nlast line');
    expect(clipboard['text/html']).toMatch(/^<pre>/);
  });

  it('leaves text without links to the browser', () => {
    draw('first words then more');
    const words = screen.getByText(/first words/);
    select(words, 0, words, words.childNodes.length);
    expect(fireEvent.copy(words, { clipboardData })).toBe(true);
    expect(clipboard).toEqual({});
  });

  it('offers a selection dragged past the end of the message', async () => {
    draw('first words then more');
    const words = screen.getByText(/first words/).firstChild!;
    const after = document.body.appendChild(document.createElement('p'));
    after.textContent = 'next';
    select(words, 'first '.length, after.firstChild!, 0);
    await openMenu();
    fireEvent.click(screen.getByTestId('message-menu-copy-selection'));
    await waitFor(() => expect(clipboard['text/plain']).toBe('words then more'));
    after.remove();
  });
});

describe('the Message actions button', () => {
  it('says it opens a menu, and whether it is open', async () => {
    draw('Hello.');
    const button = screen.getByRole('button', { name: 'Message actions' });
    expect(button.getAttribute('aria-haspopup')).toBe('menu');
    expect(button.getAttribute('aria-expanded')).toBe('false');
    await openMenu();
    expect(button.getAttribute('aria-expanded')).toBe('true');
  });

  it('is there on a long message with no spaces to wrap at', async () => {
    draw('x'.repeat(5000));
    await openMenu();
    expect(screen.getByTestId('message-menu-copy')).not.toBeNull();
  });
});
