import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { SignInProgress } from '@/workbench/protocol';
import { useSignIn } from '@/workbench/sign-in-dialog';

const { sent } = vi.hoisted(() => ({ sent: vi.fn() }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: sent }));

const choosing: SignInProgress = {
  state: 'choose',
  url: 'https://example.com/',
  code: null,
  said: '',
  standing: null,
  choice: {
    question: 'Select a plan for someone@example.com',
    options: [
      { answer: '1', label: 'g1-pro-tier' },
      { answer: '2', label: 'standard-tier' },
    ],
  },
};

function Account() {
  const { start, dialog } = useSignIn();
  return (
    <>
      <button onClick={() => void start('made-up', { id: 'work', name: 'Work' } as Parameters<typeof start>[1])}>Start</button>
      {dialog}
    </>
  );
}

describe('a question the program asks during a sign-in', () => {
  beforeEach(() => {
    sent.mockReset();
    sent.mockImplementation(async (command: { type: string }) =>
      command.type === 'profile.signin.paste'
        ? { ...choosing, state: 'signed-in', choice: null, standing: { signedIn: true, account: 'someone@example.com' } }
        : choosing,
    );
  });

  it('shows the answers and sends the one that is chosen', async () => {
    render(<Account />);
    fireEvent.click(screen.getByText('Start'));
    await screen.findByText('Select a plan for someone@example.com');
    expect(screen.queryByTestId('account-signin-url')).toBeNull();
    expect(screen.queryByTestId('account-signin-has-code')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'standard-tier' }));
    await waitFor(() => expect(screen.getByText('Signed in as someone@example.com.')).toBeTruthy());
    expect(sent).toHaveBeenCalledWith(expect.objectContaining({ type: 'profile.signin.paste', provider: 'made-up', profileId: 'work', code: '2' }));
  });
});
