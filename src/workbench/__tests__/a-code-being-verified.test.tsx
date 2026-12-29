import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';

import { useSignIn } from '@/workbench/sign-in-dialog';

/** What the server answers to each command of a sign-in. */
const { answers } = vi.hoisted(() => ({ answers: { start: vi.fn(), read: vi.fn(), paste: vi.fn() } }));
vi.mock('@/workbench/use-session', () => ({
  sendCommand: ({ type, code }: { type: string; code?: string }) => answers[type.split('.').at(-1) as keyof typeof answers](code),
}));

const asksForCode = {
  state: 'paste-the-code',
  url: 'https://example.com/',
  code: null,
  said: 'Paste the code:',
  refused: null as string | null,
  standing: null,
  choice: null as unknown,
};
const verifying = { ...asksForCode, state: 'verifying' };
const signedIn = { ...asksForCode, state: 'signed-in', standing: { account: 'first@example.com' } };
const never = new Promise(() => {});

function Account() {
  const { start, dialog } = useSignIn();
  return (
    <>
      <button onClick={() => void start('made-up', { id: 'work', name: 'Work' } as Parameters<typeof start>[1])}>Start</button>
      {dialog}
    </>
  );
}

const field = () => screen.getByLabelText<HTMLInputElement>('Sign-in code');
const submit = () => screen.getByRole<HTMLButtonElement>('button', { name: /Submit/ });

/** Enters a code in the open dialog. */
async function enter(code: string) {
  render(<Account />);
  fireEvent.click(screen.getByText('Start'));
  fireEvent.click(await screen.findByText('Enter a sign-in code'));
  fireEvent.change(field(), { target: { value: code } });
}

beforeEach(() => {
  answers.start.mockReset().mockResolvedValue(asksForCode);
  answers.read.mockReset().mockResolvedValue(asksForCode);
  answers.paste.mockReset().mockResolvedValue(verifying);
});

it('the field for the code has the focus', async () => {
  await enter('');
  expect(document.activeElement).toBe(field());
});

it('a submitted code stays in the field, with a status, from the click until the answer', async () => {
  let answer: (progress: unknown) => void = () => {};
  answers.paste.mockReturnValue(new Promise((resolve) => (answer = resolve)));
  answers.read.mockResolvedValue(verifying);
  await enter('my-code');
  fireEvent.click(submit());

  const verified = () => {
    expect(screen.getByRole('status').textContent).toContain('Signing in…');
    expect(field().value).toBe('my-code');
    expect(field().disabled).toBe(true);
    expect(submit().disabled).toBe(true);
  };
  verified();
  answer(verifying);
  await waitFor(() => expect(answers.read).toHaveBeenCalled(), { timeout: 3000 });
  verified();

  answers.read.mockResolvedValue(signedIn);
  await screen.findByText(/Signed in as first@example.com/, {}, { timeout: 3000 });
});

it('the Enter key submits the code once', async () => {
  answers.paste.mockReturnValue(never);
  await enter(' my-code ');
  fireEvent.keyDown(field(), { key: 'Enter' });
  await waitFor(() => expect(field().disabled).toBe(true));
  fireEvent.keyDown(field(), { key: 'Enter' });
  expect(answers.paste.mock.calls).toEqual([['my-code']]);
});

it('a refused code can be corrected, with the reason next to it', async () => {
  await enter('half');
  answers.read.mockResolvedValue({ ...asksForCode, refused: 'That does not look like the full code.' });
  fireEvent.click(submit());
  await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('That does not look like the full code.'), { timeout: 3000 });
  expect(field().value).toBe('half');
  expect(field().disabled).toBe(false);
  expect(screen.queryByText('Signing in…')).toBeNull();
});

it('an error of the request is shown in the dialog', async () => {
  answers.paste.mockRejectedValue(new Error('That sign-in has already ended.'));
  await enter('my-code');
  fireEvent.click(submit());
  await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('That sign-in has already ended.'));
  expect(field().value).toBe('my-code');
});

it('a chosen option shows the status too', async () => {
  answers.start.mockResolvedValue({
    ...asksForCode,
    state: 'choose',
    choice: { question: 'Select a plan', options: [{ label: 'Pro', answer: '1' }] },
  });
  answers.read.mockResolvedValue(verifying);
  render(<Account />);
  fireEvent.click(screen.getByText('Start'));
  fireEvent.click(await screen.findByText('Pro'));
  await waitFor(() => expect(screen.getByRole('status').textContent).toContain('Signing in…'));
  expect(screen.queryByLabelText('Sign-in code')).toBeNull();
});
