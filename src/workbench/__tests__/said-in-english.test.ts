/**
 * Every system message is a sentence, and it is filed by what that sentence means.
 *
 * A screenshot from 2026-08-21 showed one line: "Usage limit: the seven-day
 * window is allowed_warning until 12:00 PM", rendered in the user's group.
 * Two faults in one row. The sentence was built by pasting the wire value into
 * English prose, and the category was guessed from the line's severity, which
 * cannot tell a usage limit that is filling up from one that has blocked the
 * user's work, so both were shown to the user.
 *
 * So the words and the user are settled together, once, in a table read off
 * the SDK's own types (sdk-message-text.ts), the driver carries the answer on the
 * note, and the lines already written are restated on the way to the screen.
 * This holds all three. What it cannot see — a kind the SDK declares that the
 * table has never heard of — is the screen check's job
 * (scripts/chat-shows-what-is-yours.mjs), which reads the SDK's types and theirs
 * real record.
 */
import { describe, expect, it } from 'vitest';

import type { Audience, NoteRank } from '@/workbench/protocol';
import { inWords, KINDS_WITH_STATES, PERMISSION_MODE, saidOf, WORDS, whoFor } from '@/workbench/sdk-message-text';
import { drawnRows } from '@/workbench/system-messages';
import type { TranscriptItem } from '@/workbench/use-session';

/** A word shaped like an identifier: an underscore inside it, or a capital. */
const OFF_THE_WIRE = /\b[a-z]+(?:_[a-z]+)+\b|\b[a-z]+[A-Z]\w*\b|\b[A-Z][a-z]+[A-Z]\w*\b/;

/** One note as the reducer stores it, with or without the driver's ruling on it. */
const note = (
  kind: string,
  text: string,
  rank: NoteRank = 'note',
  audience?: Audience,
): TranscriptItem => ({
  kind: 'note',
  id: `note-${kind}-${text}`,
  rank,
  noteKind: kind,
  text,
  body: null,
  ...(audience ? { audience } : {}),
});

/** What one item is drawn as, or nothing if it is not a system message at all. */
const drawn = (item: TranscriptItem) => {
  const row = drawnRows([item])[0];
  return row.row === 'machine' ? row : null;
};

describe('what a system message says', () => {
  it('writes every state the table names without using the wire\'s own word', () => {
    const wired: string[] = [];
    for (const kind of KINDS_WITH_STATES) {
      for (const [state, word] of Object.entries(WORDS[kind].states)) {
        if (word.said === null) continue; // The message carries its own wording.
        if (OFF_THE_WIRE.test(word.said)) wired.push(`${kind}.${state}: ${word.said}`);
      }
    }
    expect(wired).toEqual([]);
  });

  it('names a reader for every state, and tells a full window from a closed one', () => {
    for (const kind of KINDS_WITH_STATES) {
      for (const state of Object.keys(WORDS[kind].states)) {
        expect(whoFor(kind, state), `${kind}.${state}`).not.toBeNull();
      }
    }
    // The row from their screenshot. Nothing to do while it merely fills up;
    // everything to do once it has actually turned work away.
    expect(whoFor('rate_limit_event', 'allowed')).toBe('machine');
    expect(whoFor('rate_limit_event', 'allowed_warning')).toBe('machine');
    expect(whoFor('rate_limit_event', 'rejected')).toBe('you');
    expect(whoFor('rate_limit_event', 'credits_required')).toBe('you');
  });

  it('says nothing about a state nobody has ruled on, rather than guessing', () => {
    expect(saidOf('rate_limit_event', 'invented_by_the_kit')).toBeNull();
    expect(whoFor('rate_limit_event', 'invented_by_the_kit')).toBeNull();
  });

  it('opens a wire word up when it has never met one, instead of printing it raw', () => {
    expect(inWords('bypassPermissions')).toBe('Bypass permissions');
    expect(inWords('error_max_turns')).toBe('Error max turns');
  });
});

describe('who the line is drawn for', () => {
  it('takes the driver\'s ruling over anything the screen would have guessed', () => {
    // Loudness would have made this theirs; the state says otherwise, and the
    // state is what the driver put on the note.
    expect(drawn(note('rate_limit_event', 'Your weekly usage limit is running low.', 'note', 'machine'))?.audience).toBe('machine');
    expect(drawn(note('rate_limit_event', 'Your weekly usage limit has run out.', 'note', 'you'))?.audience).toBe('you');
  });

  it('reads an older usage limit line off its own frozen wording', () => {
    // Written before the driver ruled, and never rewritten in the record
    // (bw-x6hb). Only one of these turned their work away.
    expect(drawn(note('rate_limit_event', 'Usage limit: the seven-day window is allowed_warning until 12:00 PM'))?.audience).toBe('machine');
    expect(drawn(note('rate_limit_event', 'Usage limit: the five-hour window is rejected until 03:20 AM'))?.audience).toBe('you');
  });
});

describe('lines already in the record', () => {
  it('says an old usage limit line again in English', () => {
    expect(drawn(note('rate_limit_event', 'Usage limit: the seven-day window is allowed_warning until 12:00 PM'))?.lines[0].text)
      .toBe('Your weekly usage limit is running low (it renews at 12:00 PM).');
    expect(drawn(note('rate_limit_event', 'Usage limit: the five-hour window is open until 12:10 AM'))?.lines[0].text)
      .toBe('Your five-hour usage limit is fine (it renews at 12:10 AM).');
  });

  it('keeps an old line that turned work away sounding like one', () => {
    // The tone IS the message: a window that stopped the work says when the
    // work starts again, and one that is only bookkeeping says when the counter turns
    // over. Restating both in the softer half put the look-alike back for every
    // record already written (bw-iiv6.11).
    expect(drawn(note('rate_limit_event', 'Usage limit: the five-hour window is rejected until 03:20 AM'))?.lines[0].text)
      .toBe('Your five-hour usage limit has run out — nothing more runs until 03:20 AM.');
    expect(drawn(note('rate_limit_event', 'Usage limit: the seven-day window is credits_required until 12:00 PM'))?.lines[0].text)
      .toMatch(/ — nothing more runs until 12:00 PM\.$/);
  });

  it('says the one line they MUST read in English, however it was written', () => {
    // Thirty-seven of these are in their record, every one drawn to them, every
    // one announcing that a chat has stopped asking before it runs things.
    expect(drawn(note('mode', 'Permission mode is now bypassPermissions.'))?.lines[0].text)
      .toBe(`This chat will now ${PERMISSION_MODE.bypassPermissions.said}.`);
    expect(drawn(note('mode', 'Permission mode is now acceptEdits.'))?.lines[0].text)
      .toBe('This chat will now auto-approve file edits.');
    // A mode this build has never met still arrives readable.
    expect(drawn(note('mode', 'Permission mode is now someNewMode.'))?.lines[0].text)
      .toBe('This chat will now some new mode.');
  });

  it('says an old rule line without the SDK\u2019s name for the rule in it', () => {
    // Six hundred of these are in their record and every word of them was the
    // wire's: the SDK names a rule by the moment it runs at and what it
    // matches, so `SessionStart:startup` handed them the moment twice \u2014 once
    // inside the name and once in the English after it (bw-iiv6.9).
    expect(drawn(note('system/hook_started', 'Hook SessionStart:startup (SessionStart)'))?.lines[0].text)
      .toBe('Your startup rule is running, when the chat opens.');
    expect(drawn(note('system/hook_started', 'Hook PreToolUse:Bash (PreToolUse)'))?.lines[0].text)
      .toBe('Your Bash rule is running, before a tool runs.');
    // A rule with nothing but a moment for a name has no name to give.
    expect(drawn(note('system/hook_started', 'Hook Stop (Stop)'))?.lines[0].text)
      .toBe('Your own rule is running, when the turn ends.');
    expect(drawn(note('system/hook_response', 'Hook SessionStart:startup ran'))?.lines[0].text)
      .toBe('Your startup rule ran.');
    expect(drawn(note('system/hook_response', 'Hook PreToolUse:Bash error: no such file'))?.lines[0].text)
      .toBe('Your Bash rule could not run: no such file.');
  });

  it('replaces a line that was never a sentence at all', () => {
    // The driver used to fall back to printing the kind itself.
    expect(drawn(note('rate_limit_event', 'rate_limit_event'))?.lines[0].text).toBe('Your usage usage limit changed.');
    expect(drawn(note('system/task_updated', 'system/task_updated'))?.lines[0].text)
      .toBe('Something changed about a subagent.');
  });

  it('leaves a sentence it does not recognise exactly as it was written', () => {
    const said = 'Usage limit restored manually at 04:00.';
    expect(drawn(note('rate_limit_event', said))?.lines[0].text).toBe(said);
  });
});
