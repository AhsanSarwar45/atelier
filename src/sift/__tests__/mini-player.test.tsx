/** The mini player shows only the video until it is tapped. */
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi, type Mock } from 'vitest';

import { video } from '@/sift/__tests__/fixtures';
import { MiniPlayer } from '@/sift/player/mini';
import { Player } from '@/sift/player/player';

const hold = { move: vi.fn(), size: vi.fn(), end: vi.fn() };
let onExpand: Mock<() => void>;
let onClose: Mock<() => void>;
let paused: boolean;
let toggled: number;
let player: Player;

beforeEach(() => {
  vi.useFakeTimers();
  [onExpand, onClose, paused, toggled] = [vi.fn<() => void>(), vi.fn<() => void>(), false, 0];
  player = new Player();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const open = (more: Partial<Parameters<typeof MiniPlayer>[0]> = {}) => {
  // jsdom plays nothing, so whether the video plays is given.
  const state = { ...player.state(), paused };
  Object.assign(player, { state: () => state, toggle: () => { toggled += 1; } });
  return render(<MiniPlayer player={player} video={video} hidden={false} passive={false} hold={hold} onExpand={onExpand} onClose={onClose} setBar={() => {}} {...more} />);
};
const controls = () => screen.getByTestId('mini-player-controls');
const button = (name: string) => screen.getByRole('button', { name });
/** A tap where no control shows lands on the button that covers the image. */
const tap = (name = 'Expand') => fireEvent.click(button(name), { detail: 1 });

it('shows no controls until the video is tapped', () => {
  open();
  expect(controls()).toHaveAttribute('data-shown', 'no');
  tap();
  expect(controls()).toHaveAttribute('data-shown', 'yes');
  expect(onExpand, 'the first tap only shows the controls').not.toHaveBeenCalled();
});

it('shows an Expand icon with the other controls', () => {
  open();
  tap();
  expect(controls()).toContainElement(screen.getByTestId('mini-player-expand-icon'));
  for (const name of ['Pause', 'Close', 'Expand']) expect(button(name)).toBeInTheDocument();
});

it('opens the page of the video on a tap beside the controls while they show', () => {
  open();
  tap();
  tap();
  expect(onExpand).toHaveBeenCalledTimes(1);
});

it('hides the controls again after a while', () => {
  open();
  tap();
  act(() => void vi.advanceTimersByTime(4000));
  expect(controls()).toHaveAttribute('data-shown', 'no');
});

it('keeps the controls while the video is paused', () => {
  paused = true;
  open();
  tap();
  act(() => void vi.advanceTimersByTime(10_000));
  expect(controls()).toHaveAttribute('data-shown', 'yes');
  fireEvent.click(button('Play'), { detail: 1 });
  expect(toggled).toBe(1);
});

it('keyboard: Expand opens the video at once, and focus shows the controls', () => {
  open();
  act(() => button('Close').focus());
  expect(controls()).toHaveAttribute('data-shown', 'yes');
  // Enter and a screen reader press a button without a pointer.
  fireEvent.click(button('Expand'), { detail: 0 });
  expect(onExpand).toHaveBeenCalledTimes(1);
});
