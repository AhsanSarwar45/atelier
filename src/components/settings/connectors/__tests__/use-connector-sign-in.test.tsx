/** A sign-in is cancelled by the name its screen gave it, and never by the connector's. */
import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';

import { useConnectorSignIn } from '@/components/settings/connectors/use-connector-sign-in';

const { sent } = vi.hoisted(() => ({ sent: vi.fn() }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: sent }));

const PAGE = 'https://sign-in.example/authorize';
const SIGN_IN = { type: 'connectors.sign-in', id: 'slack', origin: 'http://localhost' } as const;
/** The answers to the starts, in the order they were made. */
let answer: ((started: { id: string; url: string | null }) => void)[];
const calls = (type: string) => sent.mock.calls.map(([command]) => command).filter((command) => command.type === type);

beforeEach(() => {
  answer = [];
  vi.spyOn(window, 'open').mockReturnValue(null);
  sent.mockReset().mockImplementation((command: { type: string }) => {
    if (command.type === 'connectors.sign-in') return new Promise((resolve) => answer.push(resolve));
    return Promise.resolve(command.type === 'connectors.sign-in.status' ? { state: 'waiting' } : {});
  });
});

it('cancels a start before it was answered, and ignores its answer', async () => {
  const done = vi.fn();
  const { result, unmount } = renderHook(() => useConnectorSignIn(done));
  act(() => void result.current.start(SIGN_IN, false));
  const [{ attempt }] = calls('connectors.sign-in');
  unmount();
  expect(calls('connectors.sign-in.cancel')).toEqual([{ type: 'connectors.sign-in.cancel', attempt }]);
  await act(async () => answer[0]!({ id: 'slack', url: null }));
  expect(done).not.toHaveBeenCalled();
});

it('leaves a later sign-in alone when an earlier one is answered late', async () => {
  const { result } = renderHook(() => useConnectorSignIn(vi.fn()));
  act(() => void result.current.start(SIGN_IN, false));
  act(() => void result.current.start(SIGN_IN, false));
  const [first, second] = calls('connectors.sign-in').map((command) => command.attempt);
  expect(first).not.toBe(second);
  await act(async () => answer[1]!({ id: 'slack', url: PAGE }));
  await act(async () => answer[0]!({ id: 'slack', url: PAGE }));
  await waitFor(() => expect(result.current.phase).toEqual({ step: 'waiting', id: 'slack', url: PAGE }));
  expect(calls('connectors.sign-in.cancel').map((command) => command.attempt)).toEqual([first]);
});

it('has nothing to cancel once it is done', async () => {
  const done = vi.fn();
  const { result, unmount } = renderHook(() => useConnectorSignIn(done));
  act(() => void result.current.start(SIGN_IN, false));
  await act(async () => answer[0]!({ id: 'slack', url: null }));
  expect(done).toHaveBeenCalledWith('slack');
  unmount();
  expect(calls('connectors.sign-in.cancel')).toEqual([]);
});
