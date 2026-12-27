/**
 * An answer that cannot be sent says why on its card, keeps what the user
 * entered and can be sent again. Waking a stopped chat to give it an answer
 * can fail, for example when its account is signed out.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { AskAnswers } from '@/workbench/decisions';
import type { Ask } from '@/workbench/waiting';

const WHY = 'The agent could not be started: the account is signed out';
const { sendCommand } = vi.hoisted(() => ({ sendCommand: vi.fn() }));
vi.mock('@/workbench/use-session', async (load) => {
  const actual = await load<typeof import('@/workbench/use-session')>();
  return { ...actual, sendCommand };
});

const question: Ask = {
  kind: 'question', id: 'question-1', blocking: true, answers: null, parentId: null, askedBy: null,
  questions: [{
    id: 'checks', header: 'Checks', prompt: 'Which checks should run?', selection: 'multiple', allowCustom: true, secret: false,
    options: [{ id: 'unit', label: 'Unit tests' }, { id: 'e2e', label: 'Browser tests' }],
  }],
};
const plan: Ask = {
  kind: 'plan', id: 'plan-1', markdown: 'Move the cache first.', status: 'proposed', actionId: null, feedback: null,
  parentId: null, askedBy: null, actions: [{ id: 'approve', kind: 'approve', label: 'Approve' }],
};
const permission: Ask = {
  kind: 'ask', id: 'ask-1', toolName: 'Bash', title: 'rm -rf build', chosen: null, parentId: null, askedBy: null,
  options: [{ id: 'allow-once', label: 'Allow once', kind: 'allow_once' }],
};

/** Each card, how it is answered, and the button that sends the answer. */
const CARDS: [string, Ask, () => void, string][] = [
  ['a question', question, () => fireEvent.click(screen.getByRole('checkbox', { name: 'Browser tests' })), 'Answer'],
  ['a plan', plan, () => fireEvent.click(screen.getByRole('radio', { name: /Approve/ })), 'Continue'],
  ['a permission', permission, () => {}, 'Allow once'],
];

describe('a failed answer says why', () => {
  beforeEach(() => sendCommand.mockReset().mockRejectedValue(new Error(WHY)));

  for (const [name, ask, choose, send] of CARDS) {
    for (const says of [undefined, 'Question: Checks']) {
      it(`on ${name} ${says ? 'in its pin' : 'in the transcript'}`, async () => {
        render(<AskAnswers ask={ask} sessionId="chat-1" says={says} />);
        choose();
        fireEvent.click(screen.getByRole('button', { name: send }));
        await waitFor(() => expect(screen.queryByRole('alert')?.textContent ?? 'NO REASON SHOWN').toContain(WHY));
        await waitFor(() => expect(screen.getByRole('button', { name: send })).toBeEnabled());
        if (ask.kind === 'question') expect(screen.getByRole('checkbox', { name: 'Browser tests' })).toBeChecked();

        sendCommand.mockResolvedValue({});
        fireEvent.click(screen.getByRole('button', { name: send }));
        await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
        expect(sendCommand).toHaveBeenCalledTimes(2);
      });
    }
  }
});
