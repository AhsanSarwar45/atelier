import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { EMPTY, foldAll, reduce, type SessionView } from '@/workbench/fold';
import type { Provider, WbpEvent } from '@/workbench/protocol';
import { currentProviderMessages } from '@/workbench/provider-messages';
import { ChatAccount } from '@/workbench/sign-in-dialog';
import { drawnRows, NEEDS_SIGNING_IN } from '@/workbench/system-messages';
import { SystemMessageLine } from '@/workbench/transcript-rows';

const event = (seq: number) => ({ seq, sessionId: 'chat', at: new Date(seq * 1000).toISOString() });

function started(seq: number, profile: string | null, provider: Provider = 'codex'): WbpEvent {
  return {
    ...event(seq), type: 'session.started', provider, profile,
    externalId: null, model: null, cwd: '/project', permissionMode: 'default',
  };
}

function signedOut(seq: number): WbpEvent {
  return {
    ...event(seq), type: 'provider.message',
    signal: {
      id: 'condition:authentication', kind: 'authentication', phase: 'active',
      scope: 'session', severity: 'blocking', detail: 'Authentication required',
    },
  };
}

function signInRows(view: SessionView) {
  return drawnRows(view.items).filter(row => row.row === 'machine' && NEEDS_SIGNING_IN.has(row.kind));
}

function transcript(view: SessionView) {
  const id = view.profile ?? 'system';
  const provider = view.provider ?? 'codex';
  return (
    <ChatAccount.Provider value={{
      provider, profile: { id, name: id, provider, system: id === 'system' },
      start: () => {}, busy: false, refused: null, outcome: null,
    }}>
      {drawnRows(view.items).map(row =>
        row.row === 'machine' && <SystemMessageLine key={row.id} row={row} />,
      )}
    </ChatAccount.Provider>
  );
}

describe('chat account authentication', () => {
  it('never labels the newly selected account as signed out based on the previous failure', () => {
    const before = foldAll([started(1, 'personal'), signedOut(2)]);
    const { rerender } = render(transcript(before));
    expect(screen.getByTestId('chat-signin-said')).toHaveTextContent('“personal” is signed out');
    expect(screen.getByRole('button', { name: 'Sign in to personal' })).toBeVisible();

    rerender(transcript(reduce(before, started(3, 'work'))));
    expect(screen.queryByTestId('chat-signin'), 'stale sign-in warning').toBeNull();
    expect(screen.queryByRole('button', { name: /Sign in to/ })).toBeNull();
    expect(screen.queryByText('Sign in to continue')).toBeNull();
  });

  it('removes the sign-in action as soon as the live chat changes accounts', () => {
    const before = reduce(reduce(EMPTY, started(1, 'personal')), signedOut(2));
    expect(signInRows(before)).toMatchObject([{ current: true }]);
    const after = reduce(before, started(3, 'work'));
    expect(after.profile).toBe('work');
    expect(signInRows(after), 'sign-in action followed the account switch').toMatchObject([
      { current: false, lines: [{ body: 'Authentication required' }] },
    ]);
  });

  it('keeps the previous sign-in request inactive on replay and after switching back', () => {
    const events = [started(1, null), signedOut(2), started(3, 'work')];
    for (const history of [events, [...events, started(4, null)]]) {
      const view = foldAll(history);
      expect(currentProviderMessages(view.items).size, 'replay revived a sign-in request').toBe(0);
      expect(signInRows(view)).toMatchObject([{ current: false }]);
    }
  });

  it('distinguishes providers even when both use the system account', () => {
    const view = foldAll([started(1, null, 'claude'), signedOut(2), started(3, null, 'codex')]);
    expect(signInRows(view), 'sign-in action followed the provider switch').toMatchObject([{ current: false }]);
  });

  it('keeps a real sign-in request when the same account restarts', () => {
    const view = foldAll([started(1, 'personal'), signedOut(2), started(3, 'personal')]);
    expect(signInRows(view)).toMatchObject([{ current: true }]);
  });

  it('offers sign-in for a new failure on the selected account', () => {
    const view = foldAll([started(1, 'personal'), signedOut(2), started(3, 'work'), signedOut(4)]);
    expect([...currentProviderMessages(view.items)]).toEqual(['provider-message-4']);
    expect(signInRows(view)).toContainEqual(expect.objectContaining({ current: true }));
  });
});
