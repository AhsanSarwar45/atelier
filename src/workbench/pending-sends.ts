/**
 * Where each message the user has sent is rendered while it is in flight.
 *
 * The transcript is server-authored: a message is rendered from the events the
 * sidecar records, not from the act of pressing Enter. But the full round trip
 * (the POST, the actor queue, the write, the stream back) made the user's
 * message appear about a second after sending (bw-2c0x), so a sent message is
 * rendered immediately and stays until the server's copy arrives.
 *
 * A line has one id from the moment it is written: the composer names it, the
 * server keeps that id for the queued row and for the recorded message
 * (registry.rs, `message_id`). So each line is drawn in exactly one place, and
 * the place follows from what the server has said about that id:
 *
 * - recorded in the transcript: drawn there, and nowhere else;
 * - queued and not yet pushed: drawn in the queue;
 * - otherwise — just sent, or pushed into a turn that is ending for it: drawn
 *   as sent, at the end of the transcript.
 *
 * Nothing is matched by counting or by text, and a line never moves from the
 * transcript to the queue and back.
 */

import type { TranscriptItem, TranscriptMessage } from '@/workbench/fold';
import type { QueuedMessage, ImagePayload } from '@/workbench/protocol';

/** One line sent and drawn, waiting for the server to say it too. */
export interface PendingSend {
  /** The message's id, chosen here and kept by the server. */
  id: string;
  text: string;
  images: ImagePayload[];
  /** Epoch milliseconds when the user sent this message. */
  at?: number;
}

/** Where the user's unrecorded lines are drawn. */
export interface LinesInFlight {
  /** Drawn as sent, after the transcript's own rows, in the order they were sent. */
  sent: TranscriptMessage[];
  /** Drawn in the queue. */
  waiting: QueuedMessage[];
  /** The pending sends still drawn here; the rest can be released. */
  outstanding: PendingSend[];
}

/** Places every line the user has written that the transcript does not yet show. */
export function linesInFlight(
  pending: readonly PendingSend[],
  items: readonly TranscriptItem[],
  queued: readonly QueuedMessage[],
): LinesInFlight {
  const recorded = new Set(items.filter(worthDrawing).map((item) => item.id));
  const waiting = queued.filter((line) => !line.pushed && !recorded.has(line.id));
  const inQueue = new Set(waiting.map((line) => line.id));
  const outstanding = pending.filter((line) => !recorded.has(line.id) && !inQueue.has(line.id));
  const drawn = new Set(outstanding.map((line) => line.id));
  // Pushed from another window, or before a reload: the server's word alone.
  const pushed = queued.filter((line) => line.pushed && !recorded.has(line.id) && !drawn.has(line.id));
  return { sent: [...outstanding, ...pushed].map(drawnAsSent), waiting, outstanding };
}

/**
 * A line as a transcript row.
 *
 * Drawn exactly as the server's copy will be, so the swap when it arrives
 * changes nothing on the screen. A row that announced itself as unsent would
 * put a flicker in the common case — the send that works — to mark the rare one.
 */
function drawnAsSent(
  line: Pick<PendingSend, 'id' | 'text' | 'images' | 'at'> & { queuedAt?: string },
): TranscriptMessage {
  const at = line.at ?? (line.queuedAt ? Date.parse(line.queuedAt) : undefined);
  return {
    kind: 'message',
    id: line.id,
    role: 'user',
    text: line.text,
    images: line.images,
    done: true,
    parentId: null,
    composedHere: true,
    ...(typeof at === 'number' && Number.isFinite(at) && at > 0 ? { at } : {}),
  };
}

/**
 * Whether a transcript row has anything to show yet.
 *
 * A user message is built from `message.started` before the frame carrying its
 * words arrives, so for a moment the transcript holds a row that says nothing.
 * Drawn, that is an empty bubble that fills a beat later (bw-w29l), and worth
 * nothing to the user even where no line was drawn ahead of it, as in a chat
 * this browser did not send into. Until it says something, the line drawn for
 * it stands in its place.
 *
 * Only the user's own rows are hidden. An assistant message legitimately
 * begins empty and fills as it is written, and watching it do that is the point.
 * A row carrying images says something without words, and one that has
 * finished is as complete as it will ever be.
 */
export function worthDrawing(item: TranscriptItem): boolean {
  if (item.kind !== 'message' || item.role !== 'user') return true;
  return item.text !== '' || item.images.length > 0 || item.done;
}
