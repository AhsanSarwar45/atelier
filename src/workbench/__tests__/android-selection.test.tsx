/**
 * Quote, Copy as Markdown and Select all in the Android app's menu, and the
 * app's clipboard. Only `window.AtelierApp`, the object the app adds to the
 * page, is faked. The app's side is tested in `android/app/src/test`.
 */
import { act, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import { copyRich, copyText } from '@/lib/clipboard';
import { hearAndroidApp } from '@/workbench/android-app';
import type { TranscriptItem } from '@/workbench/fold';
import { MessageRepliesContext, type MessageReplies } from '@/workbench/message-menu';
import { TranscriptRow } from '@/workbench/transcript-rows';

type Message = { type: string; [field: string]: unknown };
const PLAINLY: Mentions = { split: (text) => [{ kind: 'text', text }] };

let sent: Message[];
let app: EventTarget;
let quotes: string[];
let stop: () => void;

const say = (message: Message) => act(() => void app.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) })));
const offers = () => sent.filter((one) => one.type === 'selection').map((one) => one.actions);
const copies = () => sent.filter((one) => one.type === 'copy');

function insideTheApp(version: number) {
  sent = [];
  app = Object.assign(new EventTarget(), { postMessage: (text: string) => void sent.push(JSON.parse(text) as Message) });
  (window as unknown as { AtelierApp?: unknown }).AtelierApp = app;
  stop = hearAndroidApp(() => undefined);
  say({ type: 'status', version, notifications: 'on', background: true });
}

function draw(texts: string[], replies = true) {
  const quote = (text: string) => void quotes.push(text);
  return render(
    <MessageRepliesContext.Provider value={replies ? { quote, linkTo: () => '/', edit: () => {}, resend: () => {}, fork: () => {} } as MessageReplies : null}>
      <p>outside</p>
      {texts.map((text, i) => (
        <TranscriptRow
          key={i}
          item={{ kind: 'message', id: `m${i}`, role: 'assistant', text, images: [], done: true, parentId: null } as unknown as TranscriptItem}
          sessionId="chat-1" mentions={PLAINLY} onLook={() => {}}
        />
      ))}
    </MessageRepliesContext.Provider>,
  );
}

const select = (from: Node, start: number, to: Node, end: number) => act(() => {
  window.getSelection()!.setBaseAndExtent(from, start, to, end);
  document.dispatchEvent(new Event('selectionchange'));
});
const words = (text: RegExp) => screen.getByText(text).firstChild!;

beforeEach(() => { quotes = []; });
afterEach(() => {
  stop?.();
  window.getSelection()?.removeAllRanges();
  delete (window as unknown as { AtelierApp?: unknown }).AtelierApp;
  vi.restoreAllMocks();
});

describe('the text selection menu', () => {
  it('has the actions while text in one message is selected', () => {
    insideTheApp(4);
    draw(['first words here', 'second message']);
    select(words(/first words/), 0, words(/first words/), 5);
    select(words(/first words/), 0, words(/first words/), 11);
    expect(offers(), 'a dragged handle repeats nothing').toEqual([['quote', 'copy-markdown']]);
    select(words(/outside/), 0, words(/outside/), 4);
    expect(offers().at(-1)).toEqual([]);
    select(words(/first words/), 0, words(/second message/), 6);
    expect(offers().at(-1), 'two messages are not one quote').toEqual([]);
  });

  it('has no Quote where there is no message input', () => {
    insideTheApp(4);
    draw(['first words here'], false);
    select(words(/first words/), 0, words(/first words/), 5);
    expect(offers()).toEqual([['copy-markdown']]);
  });

  it('quotes and copies only the selected text, then clears the selection', async () => {
    insideTheApp(4);
    draw(['see **bold words** now']);
    const bold = words(/bold words/);
    select(bold, 0, bold, 4);
    say({ type: 'selection', action: 'quote' });
    expect(quotes).toEqual([expect.stringMatching(/^(\*\*)?bold(\*\*)?$/)]);
    expect(window.getSelection()!.toString()).toBe('');

    select(words(/^see/), 0, bold, 10);
    say({ type: 'selection', action: 'copy-markdown' });
    await waitFor(() => expect(copies()).toEqual([{ type: 'copy', text: 'see **bold words**' }]));
  });

  it('stops when the message is gone', () => {
    insideTheApp(4);
    const { unmount } = draw(['first words here']);
    select(words(/first words/), 0, words(/first words/), 5);
    unmount();
    expect(offers().at(-1)).toEqual([]);
  });
});

describe('Select all', () => {
  const point = { x: 50, y: 20 };
  const nextFrames = () => act(async () => { await new Promise((done) => setTimeout(done, 100)); });
  /** What the browser does first when Select all is pressed. Returns whether it goes on to take the page. */
  const selectAll = () => {
    const asked = new Event('selectstart', { bubbles: true, cancelable: true });
    act(() => void document.body.dispatchEvent(asked));
    return !asked.defaultPrevented;
  };
  const selected = () => window.getSelection()!.toString();

  /** jsdom lays nothing out: every line of text is at `point`, under `top`. */
  function onAScreen(finger: boolean, top: () => Element | null) {
    vi.stubGlobal('matchMedia', () => ({ matches: finger, addEventListener() {}, removeEventListener() {} }));
    vi.stubGlobal('visualViewport', { offsetLeft: 0, offsetTop: 0, width: 200, height: 100 });
    Range.prototype.getClientRects = () => [{ left: 0, top: 10, width: 100, height: 20 }] as unknown as DOMRectList;
    document.elementFromPoint = top;
  }
  afterEach(() => {
    vi.unstubAllGlobals();
    delete (Range.prototype as Partial<Range>).getClientRects;
    delete (document as Partial<Document>).elementFromPoint;
  });

  it('takes only the message with the selected text, and asks the app for a tap on it', async () => {
    insideTheApp(4);
    draw(['first words\n\nlast words', 'second message']);
    onAScreen(true, () => words(/last words/).parentElement);
    select(words(/first words/), 0, words(/first words/), 5);
    expect(selectAll()).toBe(false);
    expect(selected()).toContain('first words');
    expect(selected()).toContain('last words');
    expect(selected()).not.toContain('second');
    await nextFrames();
    expect(sent.filter((one) => one.type === 'tap')).toEqual([{ type: 'tap', x: 0.25, y: 0.2 }]);

    const heard = vi.fn();
    const target = words(/last words/).parentElement!;
    target.addEventListener('click', heard);
    const press = (name: string) => target.dispatchEvent(new MouseEvent(name, { bubbles: true, cancelable: true, clientX: point.x, clientY: point.y }));
    expect(press('mousedown'), 'the browser shows the handles on it').toBe(true);
    expect(press('mouseup'), 'the browser would clear the selection on it').toBe(false);
    press('click');
    expect(heard).not.toHaveBeenCalled();
    press('click');
    expect(heard, 'the next press is the user\'s').toHaveBeenCalledTimes(1);
  });

  it('takes only the message in a browser on a phone', () => {
    draw(['first words', 'second message']);
    onAScreen(true, () => null);
    select(words(/first words/), 0, words(/first words/), 5);
    expect(selectAll()).toBe(false);
    expect(selected().trim()).toBe('first words');
  });

  it('takes the page outside a message, and on a computer', () => {
    draw(['first words']);
    onAScreen(true, () => null);
    select(words(/outside/), 0, words(/outside/), 4);
    expect(selectAll()).toBe(true);
    onAScreen(false, () => null);
    select(words(/first words/), 0, words(/first words/), 5);
    expect(selectAll()).toBe(true);
  });
});

describe('the clipboard', () => {
  it('is written by the app, with the HTML', async () => {
    insideTheApp(4);
    expect(await copyRich('KEY-1', '<a href="https://a.example">KEY-1</a>')).toBe(true);
    expect(await copyText('plain')).toBe(true);
    expect(copies()).toEqual([{ type: 'copy', text: 'KEY-1', html: '<a href="https://a.example">KEY-1</a>' }, { type: 'copy', text: 'plain' }]);
  });

  it('is written by the page when the app is too old, or the copy too long for Android', async () => {
    document.execCommand = vi.fn(() => true);
    insideTheApp(3);
    expect(await copyRich('KEY-1', '<b>KEY-1</b>')).toBe(true);
    stop();
    insideTheApp(4);
    expect(await copyRich('x'.repeat(200_001), '')).toBe(true);
    expect(copies()).toEqual([]);
    expect(document.execCommand).toHaveBeenCalledTimes(2);
  });
});
