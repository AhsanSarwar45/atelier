/**
 * Reads the server answers by asking a provider's CLI, which can take seconds:
 * its models, an account's defaults, who is signed in.
 *
 * A browser holds a few connections to the app, and the live updates keep some
 * of them. A page with several agent pickers sent enough of these reads at
 * once to use up the rest, and a saved setting then waited for all of them.
 * So only `MOST` of them run at a time, and the others wait here.
 */
import type { WbpCommand } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

export const MOST = 2;

let running = 0;
/** The reads that wait, by what they ask. The same question asked twice is sent once. */
const waiting = new Map<string, { start: () => void; answer: Promise<unknown> }>();

function next() {
  const [first] = waiting;
  if (!first || running >= MOST) return;
  waiting.delete(first[0]);
  first[1].start();
}

export function askProvider<T>(command: WbpCommand): Promise<T> {
  const key = JSON.stringify(command);
  // One already sent is not shared: it may have been answered before the change this one is about.
  const same = waiting.get(key);
  if (same) return same.answer as Promise<T>;
  let start = () => {};
  const answer = new Promise<void>((resolve) => {
    start = resolve;
  }).then(() => sendCommand<T>(command));
  const begin = () => {
    running++;
    start();
  };
  const done = () => {
    running--;
    next();
  };
  answer.then(done, done);
  if (running < MOST) begin();
  else waiting.set(key, { start: begin, answer });
  return answer;
}
