/**
 * Whether somebody else has a chat open right now, and whose word that is.
 *
 * The server finds the programs that hold a chat (`server/src/provider_cli/`);
 * these rules decide what the browser makes of its answer.
 */
import { describe, expect, it } from 'vitest';

import { openElsewhere, streamStillAnswers } from '@/workbench/running';

describe('when the message input is not the user’s to type in', () => {
  const OURS = 'c1';

  it('says so for a chat dormant here that a live process has open', () => {
    expect(openElsewhere('dormant', OURS, new Set([OURS]))).toBe(true);
  });

  it('does not let stale transcript state overrule the filtered outside-owner set', () => {
    expect(openElsewhere('idle', OURS, new Set([OURS]))).toBe(true);
    expect(openElsewhere('streaming', OURS, new Set([OURS]))).toBe(true);
    expect(openElsewhere('running_tool', OURS, new Set([OURS]))).toBe(true);
    expect(openElsewhere('waiting_permission', OURS, new Set([OURS]))).toBe(true);
  });

  it('leaves a sleeping chat nobody is in alone', () => {
    expect(openElsewhere('dormant', OURS, new Set(['someone-else']))).toBe(false);
    expect(openElsewhere('dormant', OURS, new Set())).toBe(false);
  });

  it('claims nothing until the stream has said what is running', () => {
    expect(openElsewhere('dormant', OURS, null)).toBe(false);
  });

  /**
   * The gap this closes: the chat is drawn a beat before the stream says what
   * is running, and a beat is long enough to type into a box that looks
   * ordinary. What the chat said about itself when it was opened answers until
   * then.
   */
  it('takes the chat’s own word for it while the stream has not spoken', () => {
    expect(openElsewhere('dormant', OURS, null, true)).toBe(true);
    expect(openElsewhere('dormant', OURS, null, false)).toBe(false);
  });

  it('lets the stream overrule what was true when the chat was opened', () => {
    expect(openElsewhere('dormant', OURS, new Set(), true)).toBe(false);
    expect(openElsewhere('dormant', OURS, new Set([OURS]), false)).toBe(true);
  });

  it('takes the chat’s opening ownership fact before the stream has spoken', () => {
    expect(openElsewhere('idle', OURS, null, true)).toBe(true);
    expect(openElsewhere('streaming', OURS, null, true)).toBe(true);
  });

  it('claims nothing about a chat the provider has no id for', () => {
    expect(openElsewhere('dormant', null, new Set([OURS]))).toBe(false);
    expect(openElsewhere('dormant', undefined, new Set([OURS]))).toBe(false);
  });
});

/**
 * The flash this closes (bw-cwap): a chat started from the app was in the
 * running set as somebody else's for the beat before the server wrote down
 * that the process was its own, and the composer showed the open-elsewhere line
 * over the new chat until the next beat. The chat's facts, read after the
 * reply, said nobody else was in it — and were the later reading.
 */
describe('streamStillAnswers', () => {
  const OURS = 'ef56704b-d82d-4c52-aa84-940c056a1006';

  it('lets the stream answer while nobody has read the facts', () => {
    expect(streamStillAnswers(1_000, null)).toBe(true);
  });

  it('lets the facts answer while the stream has not spoken', () => {
    expect(streamStillAnswers(null, 1_000)).toBe(true);
    expect(streamStillAnswers(null, null)).toBe(true);
  });

  it('lets the later reading answer', () => {
    expect(streamStillAnswers(1_000, 999)).toBe(true);
    expect(streamStillAnswers(1_000, 1_000)).toBe(true);
    expect(streamStillAnswers(999, 1_000)).toBe(false);
  });

  it('closes the flash: a stale beat naming the new chat yields to facts read after it', () => {
    const beatBeforeTheReply = new Set([OURS]);
    expect(openElsewhere('idle', OURS, streamStillAnswers(1_000, 1_500) ? beatBeforeTheReply : null, false)).toBe(false);
    // And a real terminal chat, whose facts and stream agree, is still open elsewhere.
    expect(openElsewhere('dormant', OURS, streamStillAnswers(2_000, 1_500) ? beatBeforeTheReply : null, true)).toBe(true);
  });
});
