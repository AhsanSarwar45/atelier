import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

import type { SignInProgress } from '@/workbench/protocol';
import { useSignIn } from '@/workbench/sign-in-dialog';

const { sent } = vi.hoisted(() => ({ sent: vi.fn() }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: sent }));

const failed: SignInProgress = {
  state: 'failed',
  url: null,
  code: null,
  said: 'Open this URL in a browser to sign in:\n\n  https://example.com/\n\nPaste the code:\nError: token exchange failed: "invalid_grant"\n\n',
  standing: null,
  choice: null,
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

it('shows the last line the program printed as the reason', async () => {
  sent.mockResolvedValue(failed);
  render(<Account />);
  fireEvent.click(screen.getByText('Start'));
  await screen.findByText('Sign-in failed.');
  expect(screen.queryByTestId('account-signin-reason')?.textContent).toBe('Error: token exchange failed: "invalid_grant"');
});
