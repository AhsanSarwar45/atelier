import { fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { ChatMotion, useArrival, useChatMotion, useNewBlocker, useTaskCompletion } from '@/workbench/chat-motion';
import styles from '@/workbench/chat-motion.module.css';

function Message({ id }: { id: string }) {
  const ref = useArrival('sent', id);
  return <div ref={ref}>Message</div>;
}

function Card({ done, number }: { done: boolean; number: string }) {
  const ref = useTaskCompletion(number, done);
  return <div ref={ref}>Task {number}</div>;
}

function Chat({ session = 'one', message, done = false, number = '1' }: {
  session?: string; message?: string; done?: boolean; number?: string;
}) {
  const motion = useChatMotion(session);
  return (
    <ChatMotion.Provider value={motion}>
      <button onClick={() => motion.expect('sent', 'new')}>Send</button>
      {message && <Message id={message} />}
      <Card done={done} number={number} />
    </ChatMotion.Provider>
  );
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it('animates only the next mount of the message sent in this chat', () => {
  const { rerender } = render(<Chat message="old" />);
  expect(screen.getByText('Message')).not.toHaveClass(styles.sent!);
  fireEvent.click(screen.getByText('Send'));
  rerender(<Chat message="new" />);
  expect(screen.getByText('Message')).toHaveClass(styles.sent!);
  rerender(<Chat />);
  rerender(<Chat message="new" />);
  expect(screen.getByText('Message')).not.toHaveClass(styles.sent!);
});

it('does not replay a send after switching chats', () => {
  const { rerender } = render(<Chat />);
  fireEvent.click(screen.getByText('Send'));
  rerender(<Chat session="two" />);
  rerender(<Chat message="new" />);
  expect(screen.getByText('Message')).not.toHaveClass(styles.sent!);
});

it('animates completion only when the same visible task becomes done', () => {
  const { rerender } = render(<Chat done />);
  expect(screen.getByText('Task 1')).not.toHaveClass(styles.complete!);
  rerender(<Chat />);
  rerender(<Chat number="2" done />);
  expect(screen.getByText('Task 2')).not.toHaveClass(styles.complete!);
  rerender(<Chat />);
  rerender(<Chat done />);
  const task = screen.getByText('Task 1');
  expect(task).toHaveClass(styles.complete!);
  fireEvent.animationEnd(task);
  expect(task).not.toHaveClass(styles.complete!);
});

it.each(['hidden', 'reduced'])('does not animate in a %s view', (mode) => {
  if (mode === 'hidden') vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  else vi.stubGlobal('matchMedia', () => ({ matches: true }));
  const { rerender } = render(<Chat />);
  fireEvent.click(screen.getByText('Send'));
  rerender(<Chat message="new" done />);
  expect(screen.getByText('Message')).not.toHaveClass(styles.sent!);
  expect(screen.getByText('Task 1')).not.toHaveClass(styles.complete!);
});

it('expires a send that never appeared', () => {
  const { rerender } = render(<Chat />);
  fireEvent.click(screen.getByText('Send'));
  vi.spyOn(performance, 'now').mockReturnValue(performance.now() + 6000);
  rerender(<Chat message="new" />);
  expect(screen.getByText('Message')).not.toHaveClass(styles.sent!);
});

it('ignores the first live result after a historical snapshot', () => {
  function Task({ ready, done }: { ready: boolean; done: boolean }) {
    const ref = useTaskCompletion('42', done, ready);
    return <div ref={ref}>Review</div>;
  }
  const { rerender } = render(<Task ready={false} done={false} />);
  rerender(<Task ready done />);
  expect(screen.getByText('Review')).not.toHaveClass(styles.complete!);
});

it('handles a second blocker without replaying the first one on dismissal', () => {
  function Waiting({ items }: { items: string[] | null }) {
    const ref = useNewBlocker(items);
    return <div ref={ref}>Questions</div>;
  }
  function Requests({ keys }: { keys: string[] | null }) {
    return <ChatMotion.Provider value={useChatMotion('chat')}><Waiting items={keys} /></ChatMotion.Provider>;
  }
  const { rerender } = render(<Requests keys={null} />);
  const bar = screen.getByText('Questions');
  rerender(<Requests keys={['a']} />);
  expect(bar).not.toHaveClass(styles.question!);
  rerender(<Requests keys={['a', 'b']} />);
  expect(bar).toHaveClass(styles.question!);
  rerender(<Requests keys={['a', 'b']} />);
  expect(bar).toHaveClass(styles.question!);
  fireEvent.animationEnd(bar);
  rerender(<Requests keys={['b']} />);
  expect(bar).not.toHaveClass(styles.question!);
});

it('claims a single attachment effect and clears it after cancellation', () => {
  function Tile({ id }: { id: string }) {
    const tile = useArrival<HTMLSpanElement>('attachment', id);
    return <span ref={tile}>{id}</span>;
  }
  const { result } = renderHook(() => useChatMotion('chat'));
  const motion = result.current;
  motion.expect('attachment', 'one', 'picked');
  const { rerender } = render(<ChatMotion.Provider value={motion}><Tile id="one" /><Tile id="two" /></ChatMotion.Provider>);
  const first = screen.getByText('one');
  expect(first).toHaveClass(styles.picked!);
  expect(screen.getByText('two')).not.toHaveClass(styles.picked!);
  fireEvent(first, new Event('animationcancel'));
  expect(first).not.toHaveClass(styles.picked!);
  rerender(<ChatMotion.Provider value={motion}><Tile key="remount" id="one" /></ChatMotion.Provider>);
  expect(screen.getByText('one')).not.toHaveClass(styles.picked!);
});

it('cannot confirm a failed request or erase a newer attempt', () => {
  const { result } = renderHook(() => useChatMotion('chat'));
  const motion = result.current;
  const failed = motion.expect('confirmed', 'ask');
  failed?.();
  expect(motion.take('confirmed', 'ask')).toBeUndefined();
  const previous = motion.expect('confirmed', 'ask');
  motion.expect('confirmed', 'ask');
  previous?.();
  expect(motion.take('confirmed', 'ask')).toBe('confirmed');
  expect(motion.take('confirmed', 'ask')).toBeUndefined();
});
