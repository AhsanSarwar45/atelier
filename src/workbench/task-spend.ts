/**
 * What a whole task has spent, as the server counted it.
 *
 * The gauge on the chat's line answers "how much room is left NOW", and that
 * number drops back to almost nothing every time the agent compacts the
 * conversation, so a long day's work reads as 20k with no sign of what it cost
 * to get there. This is the other number: everything the task has spent
 * from its first message, across every compaction, with its subagents' spend
 * counted in (bw-3ug7).
 */

/** One reading of spending, split the four ways a provider reports a call. */
export interface Split {
  /** Words sent fresh this turn — the smallest part of a long conversation. */
  input: number;
  /** Words written into the kept-ready copy, so the next turn need not resend them. */
  cacheWrite: number;
  /** Words read back out of that copy: most of what a long conversation costs. */
  cacheRead: number;
  /** Words the model wrote back. */
  output: number;
  /** How much of the writing was thinking. Part of `output`, not added to it. */
  thinking: number;
  /** The four of them: the same reading of a turn the gauge makes. */
  total: number;
}

/** What one model was asked for, and what it cost. */
export interface ModelShare {
  model: string;
  spend: Split;
  /** Turns this model answered. */
  turns: number;
}

/** A whole task's spending, as its record has it. */
export interface TaskSpend {
  /** What the conversation itself spent. */
  own: Pick<Split, 'total'>;
  /** What its subagents spent, all told. */
  subagents: Pick<Split, 'total'>;
  /** The two added: what the task cost. */
  total: Split;
  /** Turns the models answered — the chat's own, not its subagents'. */
  turns: number;
  /** Tool calls the chat made, its subagents' excluded. */
  toolCalls: number;
  /** How many times the agent compacted this conversation and it carried on. */
  forgettings: number;
  /** How many subagents it started. */
  subagentCount: number;
  /** One row per model, biggest first, the chat's own turns and its subagents'. */
  models: ModelShare[];
}
