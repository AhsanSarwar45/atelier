/** Leaving an editor with unsaved text asks first, whichever way the user leaves. */
import { useState } from 'react';

import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

import { confirmClose, confirmLeave, UnsavedChangesDialog, useUnsavedChanges } from '@/components/settings/unsaved-changes';

function Editor() {
  const [text, setText] = useState('saved');
  useUnsavedChanges(text !== 'saved', () => setText('saved'));
  return <textarea aria-label="Text" value={text} onChange={(e) => setText(e.target.value)} />;
}

function draw() {
  const followed = vi.fn((event: React.MouseEvent) => event.preventDefault());
  render(
    <>
      <Editor />
      <a href="/elsewhere" onClick={followed}>Elsewhere</a>
      <UnsavedChangesDialog />
    </>,
  );
  return followed;
}
const type = () => fireEvent.change(screen.getByLabelText('Text'), { target: { value: 'typed' } });
const leave = (then: () => void) => act(() => confirmLeave(then));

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
  act(() => confirmClose(close));
  expect(close).toHaveBeenCalledOnce();
  type();
  act(() => confirmClose(close));
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
  expect(close).toHaveBeenCalledTimes(2);
  expect(screen.getByLabelText('Text')).toHaveValue('saved');
  expect(screen.getByLabelText('Page text')).toHaveValue('typed');
  // Leaving the page asks about it.
  act(() => confirmLeave(close));
  expect(screen.getByRole('alertdialog')).toBeVisible();
});
