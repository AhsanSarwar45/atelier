/**
 * The model lists outside a chat's own menu (settings, workers and roles) read
 * again when the server says a provider's models changed, while they are open.
 */
import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { useProviderModels } from '@/components/settings/use-provider-models';
import { useOffered } from '@/workbench/agent-choice';
import type { ChangesFrame } from '@/workbench/live-wire';

const feed = vi.hoisted(() => ({ tell: new Set<(said: ChangesFrame) => void>() }));
vi.mock('@/workbench/live-wire', async (real) => ({
  ...(await real<typeof import('@/workbench/live-wire')>()),
  onChanges: (tell: (said: ChangesFrame) => void) => {
    feed.tell.add(tell);
    return () => feed.tell.delete(tell);
  },
}));
const sendCommand = vi.hoisted(() => vi.fn());
vi.mock('@/workbench/use-session', async (real) => ({
  ...(await real<typeof import('@/workbench/use-session')>()),
  sendCommand,
}));

const offers = (value: string) => sendCommand.mockResolvedValue({ models: [{ value, displayName: value }], efforts: [] });
const changed = (key: string) =>
  act(async () => {
    for (const tell of Array.from(feed.tell)) tell({ rev: 2, changed: [{ kind: 'models', key }] } as unknown as ChangesFrame);
  });

afterEach(() => sendCommand.mockReset());

describe.each([
  ['settings', () => useProviderModels('codex', null).models.map((model) => model.value)],
  ['workers', () => useOffered('chat', 'codex', null).models.map((model) => model.value)],
])('the model list in %s', (_where, read) => {
  it('reads again when its provider changes, and not for another', async () => {
    offers('old');
    const { result } = renderHook(read);
    await waitFor(() => expect(result.current).toEqual(['old']));

    offers('new');
    await changed('claude');
    expect(sendCommand).toHaveBeenCalledTimes(1);
    await changed('codex');
    await waitFor(() => expect(result.current).toEqual(['new']));
  });
});
