/**
 * How a link names one item of a chat (`…&message=<id>`, `@chat:<chat>#<id>`).
 *
 * An item is named by the key it is stored under, `<kind>:<id>`. A message is
 * named by its id alone: that is what every link copied before other items had
 * one holds, and a message's id may have a colon of its own (`<call>:images`,
 * or `<call>:presented` for the card a call presented).
 */
import type { TranscriptItem } from '@/workbench/fold';
import { presentedId } from '@/workbench/presented';

type OtherKind = Exclude<TranscriptItem['kind'], 'message'>;

/** What each kind of item is called where a reference to one is drawn. */
const NOUNS: Record<OtherKind, string> = {
  tool: 'tool call',
  thinking: 'thinking',
  ask: 'permission request',
  question: 'question',
  plan: 'plan',
  note: 'notice',
  notice: 'notice',
  provider_message: 'notice',
};

/** The id a link to this item carries. */
export function linkIdOf(item: Pick<TranscriptItem, 'kind' | 'id'>): string {
  return item.kind === 'message' ? item.id : `${item.kind}:${item.id}`;
}

/** The kind a link's id names, or null for a message. */
function otherKind(linkId: string): OtherKind | null {
  const kind = linkId.slice(0, Math.max(0, linkId.indexOf(':')));
  return Object.hasOwn(NOUNS, kind) ? (kind as OtherKind) : null;
}

/** What a link's id names, in words. */
export function linkedNoun(linkId: string): string {
  const kind = otherKind(linkId);
  return kind ? NOUNS[kind] : 'message';
}

/** The keys, `<kind>:<id>`, the item a link names can be drawn under. */
export function itemKeysFor(linkId: string): string[] {
  const kind = otherKind(linkId);
  // A task or grid call's own row gives way to the card it drew.
  if (kind === 'tool') return [linkId, `message:${presentedId(linkId.slice('tool:'.length))}`];
  if (kind) return [linkId];
  // A chat read straight from its record names a message by the record's own
  // id; the same message replayed into this app's store carries an `acp-` in
  // front. Either finds it.
  const bare = linkId.replace(/^acp-/, '');
  return [`message:${bare}`, `message:acp-${bare}`];
}
