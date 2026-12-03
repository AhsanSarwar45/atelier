/**
 * The SDK's own sentences, written into a conversation as if the chat had said
 * them, are read as what they are.
 *
 * The manager, 2026-08-21, on "You've hit your session limit · resets 3:50pm
 * (Asia/Karachi)" drawn as an ordinary grey paragraph: "this you hit your
 * session limit, which is the actual status that matters, shows as regular
 * message". Everything sorted by this app arrives as a message ABOUT the run,
 * with a kind on it and a state beside it. These arrive as the run's own
 * answer, so every rule the app has was watching the other door and the one
 * line that means nothing further will happen read like a sentence about code.
 *
 * These tests check four failure modes: the stop itself must be shown to the
 * user, marked as a stop; the same stop written twice in a row must be one row;
 * a usage limit that is only filling up must not be shown to the user, as with
 * the other usage-limit messages; and a real answer that happens to start the
 * same way must be left alone, because misclassifying it would hide the
 * agent's reply in a grey chip.
 */
import { describe, expect, it } from 'vitest';

import { EVERYTHING, QUIET, showing } from '@/workbench/message-filter';
import { SDK_TEXT_MESSAGES, sdkMessageKind, SPOKEN_KINDS } from '@/workbench/sdk-message-text';
import { drawnRows, familyOf, forWhom, KNOWN_KINDS, KINDS_WITH_AN_AUDIENCE, saidBy } from '@/workbench/system-messages';
import type { TranscriptItem } from '@/workbench/use-session';

/** Something in the chat's own voice, which is how all of these arrive. */
const said = (text: string, id = text): Extract<TranscriptItem, { kind: 'message' }> => ({
  kind: 'message',
  id: `msg-${id}`,
  role: 'assistant',
  text,
  images: [],
  done: true,
  parentId: null,
});

/** The line they sent, verbatim. */
const STOPPED = "You've hit your session limit · resets 3:50pm (Asia/Karachi)";

/** What is drawn before they touch a switch. */
const readerSees = (items: TranscriptItem[]) => showing(items, QUIET);

describe('the SDK talking in the chat’s own voice', () => {
  it('draws the line they sent as the stop it is, in their own half of the screen', () => {
    const rows = drawnRows([said(STOPPED)]);
    expect(rows).toHaveLength(1);
    const row = rows[0]!;
    expect(row.row).toBe('machine');
    if (row.row !== 'machine') return;
    expect(row.family).toBe('stopped');
    expect(row.audience).toBe('you');
    // Quoted, never rewritten: the time it comes back is the SDK's to know.
    expect(saidBy(row)).toBe(STOPPED);
  });

  it('reaches them with nothing switched on, and is not something they have to go and find', () => {
    expect(readerSees([said(STOPPED)])).toHaveLength(1);
    // And it is still the machine's line, so the one switch that hides the
    // machine's own bookkeeping does not take it with it.
    expect(showing([said(STOPPED)], EVERYTHING)).toHaveLength(1);
  });

  it('writes one stop once, however many times the SDK says it', () => {
    // One chat in the manager's record says it twice, seconds apart. Two rows
    // read as two separate stops.
    const rows = drawnRows([said(STOPPED, 'a'), said(STOPPED, 'b')]);
    expect(rows).toHaveLength(1);
    const row = rows[0]!;
    if (row.row !== 'machine') throw new Error('the stop was not read as the machine talking');
    expect(row.lines).toHaveLength(2);
  });

  it('keeps a window merely filling up out of their way', () => {
    // The same ruling the usage limit messages carry: nothing has stopped, so
    // there is nothing for them to do about it (bw-iiv6.3).
    const filling = said("You've used 80% of your weekly limit");
    expect(readerSees([filling])).toEqual([]);
    expect(showing([filling], EVERYTHING)).toHaveLength(1);
  });

  it('tells them when the work starts costing money, because that is theirs to stop', () => {
    const rows = drawnRows([said("You're now using usage credits")]);
    const row = rows[0]!;
    if (row.row !== 'machine') throw new Error('the switch to credits was drawn as an answer');
    expect(row.audience).toBe('you');
  });

  it('leaves the chat’s own answer alone, however it opens', () => {
    // The price of reading too much is their own words vanishing into a chip, so
    // the guard is deliberately narrow: one short line, or it is an answer.
    const answer = said("You've used up most of the weekly window, so I stopped\nthe long checks and did the cheap ones first.");
    expect(sdkMessageKind(answer.text)).toBeNull();
    expect(drawnRows([answer])[0]!.row).toBe('other');

    const essay = said(`You've hit your ${'limit '.repeat(60)}`);
    expect(sdkMessageKind(essay.text)).toBeNull();
  });

  it('reads an expired login as the account being signed out (bw-lep5.1)', () => {
    expect(sdkMessageKind('Failed to authenticate: OAuth session expired and could not be refreshed')).toBe('kit/signed_out');
  });

  it('has a family and a reader for every sentence the SDK can speak', () => {
    expect(SPOKEN_KINDS.length).toBeGreaterThan(0);
    for (const kind of SPOKEN_KINDS) {
      expect(KNOWN_KINDS).toContain(kind);
      expect(KINDS_WITH_AN_AUDIENCE).toContain(kind);
    }
  });

  it('recognises every opening the table names, and files it under its own kind', () => {
    for (const spoken of SDK_TEXT_MESSAGES) {
      for (const opening of spoken.opens) {
        expect(sdkMessageKind(`${opening} — and then some detail`)).toBe(spoken.kind);
      }
      // A stop is a stop whichever way the SDK worded it.
      if (['kit/limit_reached', 'kit/org_blocked', 'kit/signed_out'].includes(spoken.kind)) {
        expect(familyOf(spoken.kind, 'note')).toBe('stopped');
        expect(forWhom(spoken.kind, 'note')).toBe('you');
      }
    }
  });
});
