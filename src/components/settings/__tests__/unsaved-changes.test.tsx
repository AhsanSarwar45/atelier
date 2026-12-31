/** Leaving an editor with unsaved text asks first, whichever way the user leaves. */
import { useState } from 'react';

import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { UnsavedChanges, UnsavedChangesDialog, useConfirmDiscard, useUnsavedChanges } from '@/components/settings/unsaved-changes';
import { useRouter } from '@/hooks/use-router';
import { confirmMove, forgetUnsaved, pushAddress } from '@/lib/unsaved';

const { pushed } = vi.hoisted(() => ({ pushed: vi.fn() }));
vi.mock('next/navigation', () => ({ useRouter: () => ({ push: pushed }) }));

/** Where the user is. */
const at = (address: string) => window.history.replaceState(null, '', address);
beforeEach(() => {
  pushed.mockClear();
  at('/');
});

function Editor() {
  const [text, setText] = useState('saved');
  useUnsavedChanges(text !== 'saved', () => setText('saved'));
  return <textarea aria-label="Text" value={text} onChange={(e) => setText(e.target.value)} />;
}

/** The questions of the page it is drawn on, for a test to ask. */
let page: ReturnType<typeof useConfirmDiscard>;
function Page() {
  page = useConfirmDiscard();
  return null;
}

function draw() {
  const followed = vi.fn((event: React.MouseEvent) => event.preventDefault());
  render(
    <>
      <Editor />
      <a href="/elsewhere" onClick={followed}>Elsewhere</a>
      <UnsavedChangesDialog />
      <Page />
    </>,
  );
  return followed;
}
const type = () => fireEvent.change(screen.getByLabelText('Text'), { target: { value: 'typed' } });
const leave = (then: () => void) => act(() => page.confirmLeave(then));

it('leaves at once when nothing is unsaved', () => {
  draw();
  const then = vi.fn();
  leave(then);
  expect(then).toHaveBeenCalledOnce();
  expect(screen.queryByRole('alertdialog')).toBeNull();
});

it('keeps the text and stays on Cancel', () => {
  draw();
  type();
  const then = vi.fn();
  leave(then);
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(then).not.toHaveBeenCalled();
  expect(screen.getByLabelText('Text')).toHaveValue('typed');
});

it('resets the text and leaves on Discard', () => {
  draw();
  type();
  const then = vi.fn();
  leave(then);
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(then).toHaveBeenCalledOnce();
  expect(screen.getByLabelText('Text')).toHaveValue('saved');
});

it('asks before a link is followed, then follows it', () => {
  const followed = draw();
  type();
  fireEvent.click(screen.getByRole('link', { name: 'Elsewhere' }));
  expect(followed).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(followed).toHaveBeenCalledOnce();
});

it('asks the browser to confirm closing the page', () => {
  draw();
  const close = () => {
    const event = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  };
  expect(close()).toBe(false);
  type();
  expect(close()).toBe(true);
});

it('keeps the page’s own text when only an editor on it is closed', () => {
  function PageText() {
    const [text, setText] = useState('saved');
    useUnsavedChanges(text !== 'saved', () => setText('saved'), { ofPage: true });
    return <textarea aria-label="Page text" value={text} onChange={(e) => setText(e.target.value)} />;
  }
  render(<PageText />);
  draw();
  fireEvent.change(screen.getByLabelText('Page text'), { target: { value: 'typed' } });
  const close = vi.fn();
  act(() => page.confirmClose(close));
  expect(close).toHaveBeenCalledOnce();
  type();
  act(() => page.confirmClose(close));
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(close).toHaveBeenCalledTimes(2);
  expect(screen.getByLabelText('Text')).toHaveValue('saved');
  expect(screen.getByLabelText('Page text')).toHaveValue('typed');
  // Leaving the page asks about it.
  act(() => page.confirmLeave(close));
  expect(screen.getByRole('alertdialog')).toBeVisible();
});

it('asks about and discards only the text of the page that is left, when a window has several', () => {
  const pages: Record<string, ReturnType<typeof useConfirmDiscard>> = {};
  function Text({ of }: { of: string }) {
    const [text, setText] = useState('saved');
    useUnsavedChanges(text !== 'saved', () => setText('saved'));
    pages[of] = useConfirmDiscard();
    return <textarea aria-label={of} value={text} onChange={(e) => setText(e.target.value)} />;
  }
  render(
    <>
      <UnsavedChanges><Text of="first" /></UnsavedChanges>
      <UnsavedChanges><Text of="second" /></UnsavedChanges>
      <UnsavedChanges><Text of="third" /></UnsavedChanges>
    </>,
  );
  for (const of of ['first', 'second']) fireEvent.change(screen.getByLabelText(of), { target: { value: 'typed' } });
  const then = vi.fn();
  act(() => pages.third!.confirmLeave(then));
  expect(then).toHaveBeenCalledOnce();
  act(() => pages.first!.confirmLeave(then));
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(then).toHaveBeenCalledTimes(2);
  expect(screen.getByLabelText('first')).toHaveValue('saved');
  expect(screen.getByLabelText('second')).toHaveValue('typed');

  // Going to another screen loses what is typed on any of them.
  act(() => confirmMove('/settings', then));
  expect(then).toHaveBeenCalledTimes(2);
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(then).toHaveBeenCalledTimes(3);
  expect(screen.getByLabelText('second')).toHaveValue('saved');
});

describe('text typed on a settings page that a chat shows', () => {
  const CHAT = '/project?id=p1&chat=c1';
  let push: (href: string) => void;
  function Mover() {
    push = useRouter().push;
    return null;
  }
  beforeEach(() => {
    at(CHAT);
    render(
      <>
        <UnsavedChangesDialog />
        <UnsavedChanges><Editor /></UnsavedChanges>
        <Mover />
      </>,
    );
    type();
  });
  const asked = () => screen.queryByRole('alertdialog') !== null;

  it.each([['another chat', '/project?id=p1&chat=c2'], ['another tab', '/project?id=p1&tab=files'], ['another project', '/project?id=p2&chat=c1'], ['the settings', '/settings']])(
    'is asked about before the app goes to %s',
    (_to, href) => {
      act(() => push(href));
      expect(pushed).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
      expect(pushed).not.toHaveBeenCalled();
      expect(screen.getByLabelText('Text')).toHaveValue('typed');
      act(() => push(href));
      fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
      expect(pushed).toHaveBeenCalledExactlyOnceWith(href);
    },
  );

  it.each([['a diff beside the chat', `${CHAT}&diff=a.ts`], ['settings over the chat', `${CHAT}&settings=connectors`], ['the same address', CHAT]])(
    'stays, and is not asked about, when the app opens %s',
    (_to, href) => {
      act(() => push(href));
      expect(asked()).toBe(false);
      expect(pushed).toHaveBeenCalledWith(href);
      expect(screen.getByLabelText('Text')).toHaveValue('typed');
    },
  );

  it('is asked about before the address changes without the router', () => {
    const first = vi.fn();
    act(() => pushAddress('/project?id=p1&chat=c2', first));
    expect(window.location.search).toBe('?id=p1&chat=c1');
    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
    expect(first).toHaveBeenCalledOnce();
    expect(window.location.search).toBe('?id=p1&chat=c2');
  });

  it('is not asked about once what it was typed for is deleted', () => {
    act(() => {
      forgetUnsaved();
      push('/');
    });
    expect(asked()).toBe(false);
    expect(pushed).toHaveBeenCalledWith('/');
  });
});

describe('Back', () => {
  /** jsdom has no Navigation API. */
  const navigation = Object.assign(new EventTarget(), { traverseTo: vi.fn() });
  const back = (url: string) => {
    const event = Object.assign(new Event('navigate', { cancelable: true }), { navigationType: 'traverse', destination: { key: 'k', url: new URL(url, window.location.href).href } });
    act(() => void navigation.dispatchEvent(event));
    return event.defaultPrevented;
  };
  beforeEach(() => {
    navigation.traverseTo.mockClear();
    vi.stubGlobal('navigation', navigation);
    return () => vi.unstubAllGlobals();
  });

  it('asks before it leaves the page, then goes there', () => {
    at('/settings?section=chat');
    draw();
    type();
    expect(back('/settings?section=tasks')).toBe(true);
    expect(navigation.traverseTo).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
    expect(navigation.traverseTo).toHaveBeenCalledExactlyOnceWith('k');
  });

  it('does not ask when it only closes a window that has its own entry', () => {
    at('/settings?section=chat');
    draw();
    type();
    expect(back('/settings?section=chat')).toBe(false);
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });
});
