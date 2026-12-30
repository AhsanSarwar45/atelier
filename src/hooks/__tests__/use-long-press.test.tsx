import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { useLongPress } from '@/hooks/use-long-press';

const onLongPress = vi.fn();

function Box() {
  const { press, handlers } = useLongPress<string>(onLongPress);
  return <div data-testid="box" onPointerDown={(event) => press(event, 'it')} {...handlers} />;
}

const finger = { pointerType: 'touch', isPrimary: true, clientX: 20, clientY: 30 };
const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms));
/** Lifts the finger. Returns whether the browser may make a tap of it. */
const lift = () => {
  fireEvent.pointerUp(screen.getByTestId('box'), finger);
  return fireEvent.touchEnd(screen.getByTestId('box'));
};

beforeEach(() => {
  vi.useFakeTimers();
  onLongPress.mockClear();
  render(<Box />);
});
afterEach(() => vi.useRealTimers());

describe('a long press', () => {
  it('answers where the finger rests, and is not a tap when the finger is lifted', () => {
    fireEvent.pointerDown(screen.getByTestId('box'), finger);
    wait(600);
    expect(onLongPress).toHaveBeenCalledWith({ x: 20, y: 30 }, 'it');
    expect(lift(), 'the lift after a long press').toBe(false);
    expect(lift(), 'the next touch').toBe(true);
  });

  it('of a pen, which sends no touches, leaves the next tap alone', () => {
    fireEvent.pointerDown(screen.getByTestId('box'), { ...finger, pointerType: 'pen' });
    wait(600);
    fireEvent.pointerUp(screen.getByTestId('box'), { ...finger, pointerType: 'pen' });
    fireEvent.pointerDown(screen.getByTestId('box'), finger);
    expect(lift()).toBe(true);
  });

  it('leaves a tap alone', () => {
    fireEvent.pointerDown(screen.getByTestId('box'), finger);
    wait(100);
    expect(lift()).toBe(true);
    wait(600);
    expect(onLongPress).not.toHaveBeenCalled();
  });

  it.each([
    ['a finger that scrolls', () => {
      fireEvent.pointerDown(screen.getByTestId('box'), finger);
      fireEvent.pointerMove(screen.getByTestId('box'), { ...finger, clientY: 60 });
    }],
    ['a second finger', () => {
      fireEvent.pointerDown(screen.getByTestId('box'), finger);
      fireEvent.pointerDown(screen.getByTestId('box'), { ...finger, isPrimary: false });
    }],
    ['a mouse', () => fireEvent.pointerDown(screen.getByTestId('box'), { ...finger, pointerType: 'mouse' })],
  ])('is not %s', (_, begin) => {
    begin();
    wait(600);
    expect(onLongPress).not.toHaveBeenCalled();
  });
});
