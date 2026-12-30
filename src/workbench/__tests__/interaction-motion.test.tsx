import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { animateAction, prepareExit, slideSelection, useMotionChange } from '@/lib/interaction-motion';
import { useChatListPreferences } from '@/workbench/chat-list-preferences';
import { moveFile } from '@/workbench/open-files';

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  localStorage.removeItem('atelier:chat-list:motion-test');
});

it('keeps the active preview and tab identities when moving a file in either direction', () => {
  const tabs = ['one', 'two', 'three'].map(path => ({ path, preview: path === 'two' }));
  const right = moveFile(tabs, 'one', 'three');
  expect(right.map(file => file.path)).toEqual(['two', 'three', 'one']);
  expect(right[0]).toBe(tabs[1]);
  expect(moveFile(right, 'one', 'two')).toEqual(tabs);
  expect(moveFile(right, 'unknown', 'two')).toBe(right);
  expect(moveFile(right, 'two', 'two')).toBe(right);
});

it('remembers pin order and recent activity, without labeling all history unread', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-01-01T12:00:00Z'));
  const usePreferences = (id: string) => useChatListPreferences('motion-test', id);
  const { result, rerender, unmount } = renderHook(usePreferences, { initialProps: 'a' });
  act(() => result.current.togglePin('a'));
  act(() => result.current.togglePin('b'));
  expect(result.current.pins).toEqual(['b', 'a']);
  expect(result.current.unread('b', '2026-01-01T11:00:00Z')).toBe(false);
  const activity = '2026-01-01T12:01:00Z';
  vi.advanceTimersByTime(120000);
  expect(result.current.unread('b', activity)).toBe(true);
  rerender('b');
  expect(result.current.unread('a', activity)).toBe(false);
  expect(result.current.unread('b', activity)).toBe(false);
  unmount();
  const next = renderHook(usePreferences, { initialProps: 'c' });
  expect(next.result.current.pins).toEqual(['b', 'a']);
  expect(next.result.current.unread('b', activity)).toBe(false);
  act(() => next.result.current.togglePin('b'));
  expect(next.result.current.pins).toEqual(['a']);
  next.unmount();
});

it('skips initial and restored values, including changes that arrived while hidden', () => {
  const transitions: string[] = [];
  const { rerender } = renderHook(({ key, state }) => {
    useMotionChange(key, state, previous => transitions.push(previous + ' to ' + state));
  }, { initialProps: { key: 'a', state: 'pending' } });
  rerender({ key: 'b', state: 'running' });
  rerender({ key: 'b', state: 'running' });
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  rerender({ key: 'b', state: 'waiting' });
  hidden.mockReturnValue(false);
  rerender({ key: 'b', state: 'waiting' });
  expect(transitions).toEqual([]);
  rerender({ key: 'b', state: 'done' });
  expect(transitions).toEqual(['waiting to done']);
});

it('interrupts only the previous effect on the same element', () => {
  const target = document.createElement('div');
  const other = document.createElement('div');
  function start() {
    const state = { playState: 'running', cancel() { this.playState = 'idle'; } };
    return state as unknown as Animation;
  }
  target.animate = other.animate = start;
  const first = animateAction(target, 'select', []);
  const second = animateAction(other, 'select', []);
  const third = animateAction(target, 'select', []);
  expect(first?.playState).toBe('idle');
  expect(second?.playState).toBe('running');
  expect(third?.playState).toBe('running');
  vi.stubGlobal('matchMedia', () => ({ matches: true }));
  expect(animateAction(target, 'select', [])).toBeUndefined();
});

it.each(['cancel', 'finish'])('removes an inert outgoing copy on %s', event => {
  const tile = document.createElement('div');
  tile.innerHTML = '<button id="remove" data-testid="remove">Remove</button>';
  tile.getBoundingClientRect = () => new DOMRect(30, 40, 80, 80);
  const animation = new EventTarget() as Animation;
  const original = Element.prototype.animate;
  try {
    Element.prototype.animate = () => animation;
    const exit = prepareExit(tile, 'remove', [{ opacity: 1 }, { opacity: 0 }]);
    exit?.();
    const copy = document.body.lastElementChild as HTMLElement;
    expect(copy.inert).toBe(true);
    expect(copy.querySelector('[id], [data-testid]')).toBeNull();
    expect(copy.textContent).toBe('Remove');
    animation.dispatchEvent(new Event(event));
    expect(copy.isConnected).toBe(false);
  } finally {
    Element.prototype.animate = original;
  }
});

it('keeps only the latest selection marker in each list during rapid navigation', () => {
  const list = document.createElement('div');
  list.innerHTML = '<button>First</button><button>Second</button>';
  const other = list.cloneNode(true) as HTMLElement;
  const [first, second] = list.querySelectorAll('button');
  const original = Element.prototype.animate;
  try {
    class Feedback extends EventTarget {
      cancel() { this.dispatchEvent(new Event('cancel')); }
    }
    Element.prototype.animate = () => new Feedback() as unknown as Animation;
    slideSelection(list, null, first!, 'search-result');
    slideSelection(other, null, other.querySelector('button'), 'switch-chat');
    slideSelection(list, first!, second!, 'search-result');
    expect(first!.childElementCount).toBe(0);
    expect(second!.childElementCount).toBe(1);
    expect(other.querySelectorAll('[aria-hidden]')).toHaveLength(1);
    slideSelection(list, second!, null, 'search-result');
    expect(list.querySelectorAll('[aria-hidden]')).toHaveLength(0);
  } finally {
    Element.prototype.animate = original;
  }
});
