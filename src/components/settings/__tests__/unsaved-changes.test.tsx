/** Leaving an editor with unsaved text asks first, whichever way the user leaves. */
import { useState } from 'react';

import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

import { UnsavedChanges, UnsavedChangesDialog, useConfirmDiscard, useUnsavedChanges } from '@/components/settings/unsaved-changes';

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
  act(() => pages.third!.confirmNavigate(then));
  expect(then).toHaveBeenCalledTimes(2);
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(then).toHaveBeenCalledTimes(3);
  expect(screen.getByLabelText('second')).toHaveValue('saved');
});
