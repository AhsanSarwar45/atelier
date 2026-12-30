/**
 * What is filling a chat's window RIGHT NOW, piece by piece.
 *
 * The gauge on the chat's line says how full the window is; this says what is
 * in it. The two questions a reader actually has are "why is it full" and
 * "what could I take out", and neither is answerable from a number: a chat
 * sitting at 130k might be 100k of conversation, or 30k of conversation under
 * 60k of tools it will never call and three memory files nobody remembers
 * writing (bw-3ug7).
 *
 * Where the answer is depends on the provider. Most records on disk hold what
 * each turn COST, not what the prompt of the next one will be MADE OF — the
 * system prompt, the tool schemas, the skills, the memory files are never
 * written into them. So a chat this app is driving is asked, down the channel
 * that is already open and without taking a turn or spending a token (measured
 * 2026-08-20: 1.4s, 0 tokens), and a chat found on disk is told plainly that
 * it cannot be asked rather than shown a figure worked out here from a guess
 * (decision 13). A provider that does write it down is read from its record,
 * whether the chat runs or not.
 *
 * The provider's adapter on the server reads the agent's answer into this shape.
 */
import type { TaskSpend } from './task-spend';

/** One band of the window: what it is, what it costs, how much of the window that is. */
export interface WindowPiece {
  name: string;
  tokens: number;
  /** Of the whole window, so a bar can be drawn straight off it. */
  share: number;
}

/** One named thing that can be pointed at and taken out. */
export interface Weight {
  name: string;
  tokens: number;
}

/**
 * What the conversation itself is made of, as the SDK measures it.
 *
 * Its own arithmetic, and it does NOT add up to the conversation band above:
 * the SDK counts these by walking the messages and the band by measuring the
 * prompt, and on a fresh chat here the parts came to 6,587 against a band of
 * 4,504 (measured 2026-08-20). So `total` is the parts added — what a share of
 * THIS list means — and never the band's figure.
 */
export interface Inside {
  /** What the model wrote. */
  written: number;
  /** What the human typed. */
  typed: number;
  /** The calls it made. */
  calls: number;
  /** What those calls came back with — usually the biggest of them. */
  answers: number;
  /** Images, pasted files, and everything the machinery pushes in. */
  attachments: number;
  /** Context carried over from somewhere else. */
  carried: number;
  /** The rest, which the SDK could not attribute. */
  rest: number;
  /** The seven added: what a share of the lists below is measured against. */
  total: number;
  /** Which tools cost the most, call and answer together, biggest first. */
  byTool: Weight[];
  /** Which kinds of attachment cost the most, biggest first. */
  byAttachment: Weight[];
}

/** One server's tools, folded into a row a reader can act on. */
export interface ServerWeight extends Weight {
  /** How many tools it offers. */
  tools: number;
  /** How many of them are loaded rather than waiting to be fetched. */
  loaded: number;
}

/** The whole window, as the SDK has it this instant. */
export interface WindowNow {
  /** What is answering, in the SDK's own words — it names the long-window builds. */
  model: string | null;
  /** How much of the window is filled. */
  used: number;
  /** How big the window is. */
  window: number;
  /** What is left: the window less what is filled, buffer included. */
  free: number;
  /** The SDK's own percentage, which is what its `/context` prints. */
  percent: number;
  /**
   * The context usage at which the SDK auto-compacts, when
   * auto-compact is enabled. Null when auto-compact is disabled and the chat stops at the limit.
   */
  forgetsAt: number | null;
  /** The bands that are filled, biggest first. */
  pieces: WindowPiece[];
  /** The bands that are not: free space, and the room kept for compacting. */
  spare: WindowPiece[];
  /** Tools that cost nothing until they are wanted. Not part of `used`. */
  waiting: WindowPiece[];
  /** What the conversation band is made of, when the SDK says. */
  inside: Inside | null;
  /** Every memory file in the prompt, biggest first. */
  memory: Weight[];
  /** Every MCP server's tools, folded to one row each, biggest first. */
  servers: ServerWeight[];
}

/**
 * Both halves of the token usage, for one chat.
 *
 * The window is NOW and the spend is EVER, and the user needs both in front
 * of each other: the gauge drops back to nothing every time the chat forgets
 * itself, and without the second number a day's work looks like it cost 20k.
 * Either half can be missing, and when one is it says so in words a manager
 * can read rather than arriving as a null the screen has to invent a reason
 * for.
 */
export interface TokenUsage {
  window: WindowNow | null;
  /** Why the window is missing. Null when it is not. */
  windowNote: string | null;
  spent: TaskSpend | null;
  /** Why the spend is missing. Null when it is not. */
  spentNote: string | null;
}
