import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { SignInProgress } from '@/workbench/protocol';
import { useSignIn } from '@/workbench/sign-in-dialog';

const { sent } = vi.hoisted(() => ({ sent: vi.fn() }));
vi.mock('@/workbench/use-session', () => ({ sendCommand: sent }));

const KEY = 'sk-0123456789abcdef';

const askingForAKey: SignInProgress = {
  state: 'paste-the-code',
  url: null,
  code: null,
  said: '',
  standing: null,
  asks: {
    label: 'API key',
    placeholder: 'sk-…',
    secret: true,
    link: { label: 'Create an API key', url: 'https://platform.example.com/api_keys' },
  },
};

const askingForAnAddress: SignInProgress = {
  ...askingForAKey,
  url: 'https://platform.example.com/authorize',
  asks: { label: 'Address of the page you ended on', placeholder: 'http://127.0.0.1…', secret: false },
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

/** The sign-in at this step, and what it answers to the line it is given. */
async function signIn(at: SignInProgress, answer: Partial<SignInProgress> = {}) {
  sent.mockImplementation(async (command: { type: string }) =>
    command.type === 'profile.signin.paste' ? { ...at, ...answer } : at,
  );
  render(<Account />);
  fireEvent.click(screen.getByText('Start'));
  await screen.findByTestId('account-signin-dialog');
}

describe('a sign-in that asks for a key', () => {
  beforeEach(() => {
    sent.mockReset();
  });

  it('hides the key while it is typed and sends it', async () => {
    await signIn(askingForAKey, { state: 'signed-in', asks: null, standing: { signedIn: true, account: null, plan: null, how: 'API key ending in cdef', unknown: null } });
    const box = await screen.findByLabelText('API key');
    expect(box).toHaveAttribute('type', 'password');
    expect(box).toHaveAttribute('placeholder', 'sk-…');
    expect(screen.queryByText('Starting…')).toBeNull();
    fireEvent.change(box, { target: { value: ` ${KEY} ` } });
    fireEvent.keyDown(box, { key: 'Enter' });
    await waitFor(() => expect(screen.getByText('Signed in with API key ending in cdef.')).toBeInTheDocument());
    expect(sent).toHaveBeenCalledWith(expect.objectContaining({ type: 'profile.signin.paste', profileId: 'work', code: KEY }));
  });

  it('links to the page where a key is made', async () => {
    await signIn(askingForAKey);
    expect(await screen.findByRole('link', { name: 'Create an API key' })).toHaveAttribute('href', 'https://platform.example.com/api_keys');
  });

  it('says why a key was refused and asks again', async () => {
    await signIn(askingForAKey, { refused: 'This API key is not valid.' });
    fireEvent.change(await screen.findByLabelText('API key'), { target: { value: KEY } });
    fireEvent.click(screen.getByRole('button', { name: 'Submit' }));
    expect(await screen.findByText('This API key is not valid.')).toBeInTheDocument();
    expect(screen.getByLabelText('API key')).toHaveValue('');
  });

  it('asks for the last address in its own words, beside the page to open', async () => {
    await signIn(askingForAnAddress);
    expect(await screen.findByTestId('account-signin-url')).toHaveAttribute('href', 'https://platform.example.com/authorize');
    fireEvent.click(screen.getByTestId('account-signin-has-code'));
    expect(screen.getByLabelText('Address of the page you ended on')).not.toHaveAttribute('type', 'password');
  });
});
