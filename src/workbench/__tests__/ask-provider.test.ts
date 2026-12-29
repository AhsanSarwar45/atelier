/** Slow reads of a provider leave connections free for everything else. */
import { beforeEach, expect, it, vi } from 'vitest';

import { MOST, askProvider } from '@/workbench/ask-provider';
import type { Provider } from '@/workbench/protocol';

interface Sent {
  command: { type: string; model?: string };
  answer: (value: unknown) => void;
  refuse: (error: Error) => void;
}
const sent: Sent[] = [];
vi.mock('@/workbench/use-session', () => ({
  sendCommand: (command: Sent['command']) =>
    new Promise((answer, refuse) => {
      sent.push({ command, answer, refuse });
    }),
}));

const models = (model: string) => askProvider<string>({ type: 'provider.models', provider: 'one' as Provider, model });
const settled = () => new Promise((resolve) => setTimeout(resolve));

beforeEach(() => {
  sent.length = 0;
});

it('sends a few at a time, in the order they were asked, and goes on after a failed one', async () => {
  const answers = ['a', 'b', 'c', 'd'].map(models);
  const failed = expect(answers[0]).rejects.toThrow('timed out');
  await settled();
  expect(sent.map((s) => s.command.model)).toEqual(['a', 'b']);
  expect(sent).toHaveLength(MOST);

  sent[0].refuse(new Error('timed out'));
  await failed;
  await settled();
  expect(sent.map((s) => s.command.model)).toEqual(['a', 'b', 'c']);

  sent[1].answer('B');
  sent[2].answer('C');
  await settled();
  sent[3].answer('D');
  expect(await Promise.all(answers.slice(1))).toEqual(['B', 'C', 'D']);
});

it('sends a question that is asked again while it waits once, and never shares one already sent', async () => {
  const [first, , again, more] = ['a', 'b', 'a', 'a'].map(models);
  await settled();
  expect(sent.map((s) => s.command.model)).toEqual(['a', 'b']);
  sent[0].answer('before');
  await settled();
  expect(sent.map((s) => s.command.model)).toEqual(['a', 'b', 'a']);
  sent[1].answer('B');
  sent[2].answer('after');
  expect(await first).toBe('before');
  expect(await Promise.all([again, more])).toEqual(['after', 'after']);
});
