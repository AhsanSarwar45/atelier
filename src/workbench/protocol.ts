/**
 * WBP — the workbench protocol.
 *
 * The one vocabulary every agent provider is translated into. Drivers emit these
 * events and accept these commands; nothing provider-specific crosses the seam,
 * which is what makes another provider one new adapter on the server.
 *
 * Design and the full intended vocabulary: docs/agent-workbench.md §2.
 * This file carries the part that is built. Events for diffs, todos,
 * subagents and images arrive with their work items.
 *
 * Imported by the Next.js app as `@/workbench/protocol` and by the sidecar
 * over a relative path, so the two can never drift apart.
 */

import type { ExternalSession } from './chat-state';
import type { ChatWidget } from './chat-widgets';
import type { ConnectorCommand } from './connectors';
import type { EditChange } from './line-diff';
import type { PlanUsage } from './plan-usage';
import type { WireCommandType, WireEventType, WireWatchFrameKind } from './protocol-wire.generated';
import type { ProviderMessageKind, ProviderMessageSignal } from './provider-messages';

/**
 * The id of a provider the server runs. Which ones there are, and all that is
 * known about them, is `providers.list` (provider-list.ts): no id is written in
 * the screens.
 */
export type Provider = string;

/**
 * What a session is doing. The three `waiting_*` values plus `ended` are
 * "blocked on the human" — the waiting-on-you tray is a filter over this and
 * nothing more.
 */
export type SessionState =
  | 'starting'
  | 'idle'
  | 'thinking'
  | 'streaming'
  | 'running_tool'
  | 'waiting_for_agents'
  | 'waiting_permission'
  /**
   * Compacting the context. The one chat state whose duration can
   * be predicted, and so the one that gets a bar rather than a clock
   * (compaction-progress.ts).
   */
  | 'compacting'
  /** Stopped by the user: its process runs and the agent does nothing. */
  | 'stopped'
  | 'errored'
  /** Closed: no process. Its next message starts one. */
  | 'dormant';

/**
 * Whether no driver of ours is attached to this chat.
 *
 * The one test behind every "somebody else has it" on every screen. Every agent
 * this app drives is itself a process of its provider and leaves the same trace
 * on the machine a terminal does, so the trace alone cannot tell our own chat from
 * a stranger's — what tells them apart is that a chat we drive is idle between
 * turns and never closed.
 *
 * The chat's own line has always asked it. The list did not, which is how one
 * chat drew "external" on the list and "Ready" in the bar above it at the same
 * moment (bw-jaoz.2). Here, so neither can ask it differently.
 */
export function isClosed(state: SessionState): boolean {
  return state === 'dormant';
}

/**
 * A button on a permission card.
 *
 * `kind` is the protocol's own word for what the button does, and is the only
 * part of the button that reads the same for every agent: the id is the agent's
 * vocabulary ("allow-once", "allow-with-updates", "reject") and so is the label
 * ("Yes", "No"). A refusal arrives from ACP as `reject_once` or `reject_always`
 * — never as `deny`, which was the only refusal this union named, so nothing
 * looking for a refusal ever found one (bw-t26l.20). `deny` stays for the
 * questions the app raises itself.
 */
export interface AskOption {
  id: string;
  label: string;
  /** How far it reaches, for a label that does not say. */
  description?: string;
  kind: 'allow_once' | 'allow_always' | 'reject_once' | 'reject_always' | 'deny' | 'answer';
}

/**
 * What a card is marked with when nobody answered it.
 *
 * Stopping a turn, or losing the provider under it, closes every card still
 * open. The server marks them with this rather than with an option id, because
 * none was pressed. Kept in step with `NOBODY_ANSWERED` in
 * `server/src/workbench/lifecycle.rs`.
 */
export const NOBODY_ANSWERED = 'provider_stopped';

/**
 * What a card answered by the app is marked with.
 *
 * Kept in step with `ANSWERED_BY_APP` in `server/src/workbench/answering.rs`.
 */
export const ANSWERED_BY_APP = 'atelier';

/** Whether a button on a permission card is the one that refuses. */
export function refuses(kind: AskOption['kind']): boolean {
  return kind === 'reject_once' || kind === 'reject_always' || kind === 'deny';
}

/** One provider-neutral choice in a question form. */
export interface QuestionOption {
  /** Stable only within its question; provider labels are not assumed unique. */
  id: string;
  label: string;
  description?: string;
  /** Optional Markdown comparison shown without changing the selected answer. */
  preview?: string;
}

/** One field in a provider-neutral question form. */
export interface QuestionField {
  id: string;
  header: string;
  prompt: string;
  selection: 'single' | 'multiple' | 'text';
  options: QuestionOption[];
  allowCustom: boolean;
  secret: boolean;
}

/** What the user supplied for one question. */
export interface QuestionAnswer {
  questionId: string;
  optionIds: string[];
  customText?: string;
  /** One annotation for the whole question. */
  note?: string;
}

export interface QuestionResponse {
  answers: QuestionAnswer[];
}

export type PlanStatus = 'proposed' | 'approved' | 'changes_requested' | 'rejected' | 'superseded';
export type PlanActionKind = 'approve' | 'request_changes' | 'reject' | 'implement';

/** An action the provider can actually perform for a proposed plan. */
export interface PlanAction {
  id: string;
  kind: PlanActionKind;
  label: string;
  description?: string;
  acceptsFeedback?: boolean;
}

export interface PlanResponse {
  actionId: string;
  feedback?: string;
}

/**
 * Cost exactly as the provider reports it (design decision 12): dollars or
 * tokens. The two are never converted into each other and never summed.
 */
export type Cost =
  | { kind: 'usd'; usd: number }
  | { kind: 'tokens'; input: number; output: number; total: number };

/** A provider plan row. A single row naming an epic becomes its board-backed checklist. */
export interface TodoItem {
  id: string;
  text: string;
  status: 'pending' | 'in_progress' | 'completed';
}

/** An attachment on a message: an image, or any other file it carries. */
/**
 * A message the user wrote while the agent was working and chose to hold.
 *
 * It is not part of the conversation yet: it belongs to the user until it is
 * sent, which is why it is kept and drawn apart from the transcript and why it
 * survives a reload (bw-r54j.1).
 */
export interface QueuedMessage {
  id: string;
  sessionId: string;
  text: string;
  images: ImagePayload[];
  parts: PromptPart[] | null;
  /** When it was queued, as an ISO timestamp. */
  queuedAt: string;
  /** Sent now by the user: the turn is ending for it, so it is drawn as sent, not as waiting. */
  pushed?: boolean;
  /** Set when Atelier left it waiting on its own (a ledger summary, a report): who sent it. */
  from?: MessageFrom;
}

/** Who sent a message Atelier wrote on its own: a kind and a short label. */
export interface MessageFrom {
  kind: string;
  label: string;
  /** The watcher that sent it, for a watcher's notes: its chat and id. */
  watcher?: WatcherRef;
  /** Every watcher whose notes were merged into it, in order, when more than one. */
  watchers?: WatcherRef[];
}

/** A watcher by the chat it belongs to and its id there. */
export interface WatcherRef {
  session: string;
  id: string;
}

export interface ImagePayload {
  mime: string;
  /**
   * The bytes themselves, for anything written before there was a store to
   * keep them in — and, for a moment, for a file the message input has read but
   * not yet handed over. Everything else names its file in `asset` instead.
   */
  dataUrl: string;
  alt: string;
  /**
   * The name this file was kept under, in the app's content-addressed store.
   *
   * The message carries this rather than the bytes: the event log is handed to
   * every browser on every snapshot and kept for the life of the chat, so a
   * video inside it would be re-sent in full each time and stored forever
   * (bw-oamr.5). Use `attachmentSrc` to point at it.
   */
  asset?: string;
  /**
   * Where the file sits on this machine, when it is a place rather than bytes.
   *
   * A path typed into the message input names a file nobody read: there is no
   * `dataUrl` and no `asset`, only somewhere to go and look. `attachmentSrc`
   * takes this as its last answer, which is what lets a typed path be drawn by
   * the same tile as an attached one (bw-oamr.8).
   */
  path?: string;
  /** How many bytes it is, when the store has weighed it. */
  size?: number;
  /**
   * The shape of the image, in pixels, read off its header when it was
   * attached.
   *
   * Carried rather than worked out on the spot, because once the bytes live in
   * the store there is nothing here to read a header out of — and without a
   * size the image's space cannot be reserved before it decodes, which caused
   * the layout shift bw-cdav.3 fixed.
   */
  width?: number;
  height?: number;
  /**
   * Where this image belongs in the message's text, as an offset into it.
   *
   * Set by the composer, which is the only place that knows where the badge sat
   * in the message input. Absent on an image from anywhere else — a chat the app
   * only follows, or a record written before this — and those still draw above
   * the words, as every image used to (bw-oamr.2).
   */
  at?: number;
}

/**
 * Where an image sits between the words of a prompt.
 *
 * A part names its image; the image itself rides once, in the prompt's own
 * `images`, and the server pairs the two by id. Carrying the whole `dataUrl`
 * here as well put every attachment on the wire twice in one document, which
 * halved what a message could hold before the server refused it (bw-ad3r.3).
 * The old inline shape is still read by the server, for a page open across the
 * change, but nothing sends it any more.
 */
export type PromptPart =
  | { type: 'text'; text: string }
  | { type: 'image'; id: string }
  | { type: 'image'; image: ImagePayload }
  /** What the page the message was written on showed. For the agent only. */
  | { type: 'page'; text: string };

/** A pair the agent asks the conversation to hold together for inspection. */
export interface ImageComparison {
  mode: 'side_by_side' | 'wipe';
  before: ImagePayload;
  after: ImagePayload;
}

/** Anything the transcript can open in the full-screen image viewer. */
export type LookableImage = ImagePayload | ImageComparison;

/**
 * Opens one of those full screen. `set` is the run of files it was clicked
 * among — a message's grid, the message input's tray — so the viewer can step to
 * the one before and the one after without closing.
 */
export type OnLook = (image: LookableImage, set?: readonly ImagePayload[]) => void;

/**
 * One entry in the message input's `/` menu: a command the install has, or a skill
 * it can run. Both are typed the same way, so both are listed the same way
 * (docs/agent-workbench.md §7).
 */
export interface CommandInfo {
  /** Without the leading slash. */
  name: string;
  /** The name a person gave it, when that is not the name typed — an Atelier skill's library name. */
  title?: string;
  description: string;
  /** What its argument looks like, in the provider's own words. */
  argumentHint?: string;
  kind: 'command' | 'skill';
  /** How this provider executes the entry selected from the shared menu. */
  execution?: 'native' | 'skill' | 'shared';
}

/** One model this session could be switched to, as the provider names it. */
export interface ModelChoice {
  value: string;
  /**
   * The exact model the row runs. The row may be an alias, which the provider
   * moves to another model with a CLI update; a chat and the starred default
   * are kept on this instead.
   */
  resolvedModel?: string;
  displayName: string;
  /** Runtime-supplied identity used for grouping and logos; never inferred billing ownership. */
  family?: string;
  publisher?: string;
  /** Hidden execution backend, relevant only when reconnecting a local model. */
  runtime?: string;
  description?: string;
  /**
   * Which band of the menu this row belongs to. `alias` is a name pinned to
   * whatever the provider released last; `version` is one numbered release, asked
   * for by name. The picker rules a line where the band changes.
   */
  group?: 'alias' | 'version';
  /**
   * Why this model cannot be chosen on this install. A row that says so is
   * still drawn — a reader looking for a model they remember deserves to be told
   * what became of it rather than left to doubt the menu.
   */
  unavailable?: string;
}

/** One provider-supported reasoning budget. Values stay in provider spelling. */
export interface EffortChoice {
  value: string;
  displayName: string;
  description?: string;
  /** Why the provider cannot keep it as an account's default. Without it, it can. */
  cannotBeDefault?: string;
}

export interface SessionConfigOption {
  id: string;
  name: string;
  description?: string;
  type: 'boolean' | 'select';
  currentValue: boolean | string;
  options?: Array<{ value: string; name: string; description?: string }>;
}

/** One provider-defined working style, independent of tool permissions. */
export interface CollaborationModeChoice {
  value: string;
  displayName: string;
  description?: string;
}

export interface AgentDefinition {
  name: string;
  description: string;
  source: 'project' | 'user';
}

/**
 * The durable identity of one logical event in a provider's own history.
 *
 * Providers may deliver the same history live, from a replayed record, or as
 * a complete snapshot. `eventId` names the logical WBP event rather than that
 * particular delivery, so all three roads meet at one storage key. A native
 * record that expands into several WBP events gives each part its own stable
 * suffix (for example `call-7:started` and `call-7:completed`).
 *
 * Optional while the existing drivers are migrated. Events created only by
 * Atelier, and old persisted rows, have no provider identity and retain their
 * append-only behaviour.
 */
export interface ProviderEventIdentity {
  provider: Provider;
  threadId: string;
  eventId: string;
  delivery: 'live' | 'replay' | 'snapshot';
  /** Provider cursor or record position, retained for diagnostics/checkpoints. */
  cursor?: string;
}

/**
 * Where an event belongs in the recursive execution graph.
 *
 * A transcript projection may nest an event, show it in a child conversation,
 * and raise a notification from it. Those are views of this one ownership
 * record, not separately ingested assistant messages.
 */
export interface ExecutionContext {
  /** Native or logical conversation that owns the event. */
  conversationId: string;
  /** Agent that performed the operation or produced the message. */
  actorId: string;
  /** Provider-supplied role/name when known. */
  actorName: string | null;
  /** Agent that delegated this actor, null for the conversation root. */
  parentActorId: string | null;
  /** Operation this event describes, when it describes one. */
  operationId: string | null;
  /** Operation that owns this child conversation/run. */
  parentOperationId: string | null;
}

/** Fields every event carries. `seq` is per-session and monotone. */
interface EventBase {
  seq: number;
  sessionId: string;
  at: string;
  providerEvent?: ProviderEventIdentity;
  execution?: ExecutionContext;
}

/**
 * A command this app is running for an agent, as the terminal that runs it.
 *
 * ACP's own shape for "this tool call IS a command"
 * (`ToolCallContent::Terminal`): the agent asks the CLIENT to create the
 * terminal, so this side owns the process and is the only one that knows the
 * command line, where it ran, and how it ended. That last part is what makes
 * a terminal row incapable of hanging — no provider has to remember to tell
 * us it finished, because we are the one that ran it.
 *
 * `running` is the whole of the difference between a command still going and
 * one that is over. Both `exitCode` and `signal` are absent while it runs, and
 * a command killed by a signal has no exit code to report at all.
 */
export interface TerminalRun {
  terminalId: string;
  /** The command line as it would be typed, not the wire's program-and-args. */
  command: string;
  cwd: string;
  /** What it has printed so far, standard output and standard error interleaved. */
  output: string;
  /** Whether the head of the output was dropped to stay inside the byte cap. */
  truncated: boolean;
  exitCode: number | null;
  signal: string | null;
  seconds: number;
  running: boolean;
}

export type WbpEvent = EventBase &
  (
    | { type: 'session.started'; provider: Provider; externalId: string | null; model: string | null; cwd: string; permissionMode: string; autoApprove?: boolean; effort?: string | null; collaborationMode?: string | null; profile?: string | null }
    | {
        type: 'session.state';
        state: SessionState;
        /**
         * The driver's own word, or null to be drawn in the screen's. Null on
         * everything the driver publishes as a turn runs: four screens share
         * one word per standing (chat-state.ts, OWN_WORD) and a word invented
         * at the boundary would be a fifth opinion (bw-xfb4).
         */
        label: string | null;
        /**
         * What it is doing, in the words of its own call — the command in
         * flight. Drawn beside the word, never in place of it.
         */
        detail?: string | null;
        /**
         * The call in flight, as the tool and arguments it was made with, for
         * the screen to say in its own words. Sent with `detail` rather than
         * instead of it: the screen has a sentence for every call it knows and
         * `detail` is the floor for one it does not (bw-gci9).
         */
        call?: RanCall | null;
        /** When this state+label+detail began (ISO), sent on snapshots from live_status. */
        since?: string | null;
        /** When the current busy turn began (ISO), sent on snapshots from live_status. */
        turnSince?: string | null;
      }
    /**
     * Everything this session can offer: the commands and skills the install
     * has, the models it could switch to, the permission modes it accepts, and
     * which of the steering controls its provider has for the work it sends away.
     * Sent when the session announces itself, and again whenever the provider
     * pushes a new list (docs/agent-workbench.md §7).
     */
    | {
        type: 'session.menu';
        sharedLibrary?: { revision: string; items: { id: string; name: string; kind: string; source: string; state: string; automatic?: boolean }[] };
        commands: CommandInfo[];
        skills: string[];
        models: ModelChoice[];
        permissionModes: string[];
        collaborationModes?: CollaborationModeChoice[];
        efforts?: EffortChoice[];
        agentDefinitions?: AgentDefinition[];
        configOptions?: SessionConfigOption[];
        /**
         * Which of the three steering controls this session's provider actually
         * has (docs/agent-workbench.md §8.2.7). A control that is not named
         * here is not drawn: a button that cannot do the thing written on it
         * is worse than no button (decision 13).
         *
         * Per session rather than per install, because it is a provider's answer
         * and a chat is of one provider. A chat nobody is driving names none of
         * them, which is the truth — there is nothing there to steer with.
         */
        agentControls: AgentControl[];
        /**
         * Which API this chat's agent is actually talking to, as the agent
         * itself reports it (`providers/list`). Absent from an agent that has
         * no providers capability, which is most of them.
         */
        providers?: ApiProvider[];
      }
    /**
     * What the session is set to now — after the user changed one of them from
     * the picker, or after the tool changed one by itself (approving a plan
     * ends plan mode). A field that is `null` is one this message says nothing
     * about, and the user keeps what it had (bw-1u1.43).
     */
    | { type: 'session.pinned'; permissionMode: string | null; autoApprove?: boolean; workers?: WorkersChoice | null; model: string | null; effort?: string | null; collaborationMode?: string | null; title?: string | null; titleSource?: 'user' | 'prompt'; configOptions?: Array<{ id: string; currentValue: boolean | string }> }
    | { type: 'session.ended'; reason: string }
    /**
     * `parentToolCallId` is set when a SUBAGENT said this, and names the
     * call that started it — the same attribution `tool.started` carries, so a
     * subagent's words draw under the call they belong to instead of in the middle
     * of its owner's answer (bw-7ks.22.2).
     *
     * Written only when there is a parent to name, which is why it is optional
     * rather than nullable: almost every message in a log is the main agent's,
     * and a field on every one of them is paid a million times over.
     */
    | {
        type: 'message.started';
        messageId: string;
        role: 'user' | 'assistant';
        parentToolCallId?: string;
        /**
         * Set when this app's own composer wrote the message, so the transcript
         * knows it is their words without having to guess from how they read.
         */
        composedHere?: boolean;
        /** Set when Atelier itself sent the message: what kind of sender, and a short label. */
        from?: { kind: string; label: string };
      }
    | { type: 'text.delta'; messageId: string; text: string }
    /**
     * The agent's own reasoning, word by word. Drawn dim, and collapsed once it
     * answers. A thinking block has no `message.started` of its own — the first
     * delta creates it — so the attribution rides here, on the same terms.
     */
    | { type: 'thinking.delta'; messageId: string; text: string; parentToolCallId?: string }
    /**
     * How much thinking has been done, when the thinking itself is withheld.
     * The API sends only pings during redacted thinking, and this is the provider's
     * own estimate — approximate, and the only sign of life there is.
     */
    | { type: 'thinking.progress'; tokens: number }
    /**
     * `machine` is set when the finished message turned out to be the
     * program's words and not the model's or the user's (see {@link SystemMessageText}).
     */
    | { type: 'message.completed'; messageId: string; machine?: SystemMessageText }
    /** The user pulled an unanswered, locally echoed prompt back into the composer. */
    | { type: 'message.retracted'; messageId: string }
    | { type: 'prompt.queued'; message: QueuedMessage; first?: boolean }
    | { type: 'prompt.released'; queuedId: string; reason: 'sent' | 'dropped' }
    | {
        type: 'tool.started';
        toolCallId: string;
        /** The tool in Atelier's own vocabulary; the adapter translates the provider's name. */
        name: string;
        input: Record<string, unknown>;
        title: string;
        /** Set when the call was made by a subagent; the id of the call that spawned it. */
        parentToolCallId: string | null;
        /**
         * What ACP itself says this call is: `read`, `edit`, `execute` and the
         * rest of `ToolKind`. Null when the agent did not say. Every rule in
         * `tool-call-summary.ts` guesses this from the tool's NAME, which only
         * works for names it has heard of (bw-t26l.20).
         */
        acpKind?: string | null;
        /** Set when the call goes to an MCP server. */
        mcp?: McpCall;
        /** Set when one call carried several: what each of them was, in order. */
        carries?: CarriedCall[];
        /** The files this call says it touched, and where in them. Null when it named none. */
        locations?: { path: string; line?: number | null }[] | null;
        /** The name of the subagent this call addresses by id (`SendMessage` `to`), when the chat has it. */
        addressee?: string;
      }
    | {
        type: 'tool.completed';
        toolCallId: string;
        ok: boolean;
        output: string;
        title?: string;
        /** The terminal this call ran, when it ran one. See {@link TerminalRun}. */
        terminal?: TerminalRun | null;
        /** The widgets the presenter printed, read before the output was cut (bw-yh4nu). */
        media?: ImagePayload[];
        presented?: ChatWidget[];
      }
    /**
     * How long this call has been running, as the provider counts it, and — when the call started a subagent
     * — what that subagent is doing now, in its own words. The provider asks the
     * subagent's own conversation for a short present-tense line every half
     * minute; it belongs on the row that started it, not as another line in the
     * transcript (bw-7ks.22.2).
     */
    | {
        type: 'tool.progress';
        toolCallId: string;
        seconds: number;
        summary?: string;
        /** The terminal this call is running, while it runs it. See {@link TerminalRun}. */
        terminal?: TerminalRun | null;
      }
    /**
     * A subagent or background task the chat started, from the moment it is
     * started (docs/agent-workbench.md §8.2.7). One row in the panel, whatever the
     * kind: a subagent, a command left running, a watch, a scripted run are
     * all work the chat is waiting on, and the kind is a mark on the row rather
     * than a different list.
     *
     * `toolCallId` names the call that started it where there was one — a subagent
     * is a Task call and its row opens onto the same conversation the
     * transcript nests under that call. A command left running in the
     * background was never a call of its own, so it carries none.
     *
     * `model` is what the caller knew at the time, which for a subagent is
     * usually nothing: the model it actually ran arrives with its first words
     * (their `message.model`) or with its result, and `agent.progress` carries
     * it up when it does. `effort` arrives the same way.
     */
    | {
        type: 'agent.started';
        agentId: string;
        toolCallId: string | null;
        kind: AgentKind;
        /** The brief, in the sender's own words. One line. */
        what: string;
        /** Which subagent type the SDK was asked for, when it says. */
        agentType: string | null;
        model: string | null;
        /** The reasoning effort it runs at, when anything has said. */
        effort?: string | null;
      }
    /**
     * The numbers on a row, refreshed while it runs. Every field is what the
     * SDK last said, not a delta: a reader that missed one is not wrong after
     * the next.
     *
     * `doing` is the subagent's own present-tense line, asked of its own
     * conversation about twice a minute (bw-7ks.22.2). Left out rather than
     * sent empty, on the same terms as `tool.progress`: an absent line means
     * "still whatever it last said".
     */
    | {
        type: 'agent.progress';
        agentId: string;
        seconds: number;
        tokens: number;
        /** How many calls it has made of its own. */
        calls: number;
        /** Provider-confirmed final accounting that arrived after completion. */
        finalUsage?: boolean;
        doing?: string;
        model?: string;
        effort?: string;
        /** Set when the SDK says this row is now running elsewhere, or is now in the background. */
        state?: AgentState;
        /** A workflow's phases and agents, whole. Absent means unchanged. */
        workflow?: WorkflowProgress;
      }
    /**
     * It answered, gave up, or was stopped. `result` is its last word — kept on
     * the row, because a finished row that throws its answer away is a row the
     * reader has to go and find the answer for.
     */
    | {
        type: 'agent.finished';
        agentId: string;
        state: 'done' | 'failed' | 'stopped';
        seconds: number;
        tokens: number;
        calls: number;
        model: string | null;
        effort?: string | null;
        result: string | null;
        /** A workflow's phases and agents as it ended. Absent means unchanged. */
        workflow?: WorkflowProgress;
      }
    /**
     * A finished subagent runs again, because the main agent sent it a message
     * (`SendMessage`). Its row reopens; its answer will be
     * only what it says this time, and a later `agent.finished` ends it again.
     */
    | { type: 'agent.resumed'; agentId: string }
    /**
     * A word the user typed for a running agent, and where it actually went.
     *
     * Neither provider offers a private channel into a subagent that is already
     * running, so this event says what happened rather than what one would
     * wish had: the message went to the chat that started the subagent, naming which
     * subagent it was for (docs/agent-workbench.md §8.2.7). Kept on the row,
     * because a user who typed it needs to see both that it was said and how
     * it was said — a word drawn as delivered would be a lie about the road it
     * took.
     */
    | { type: 'agent.relayed'; agentId: string; text: string }
    /**
     * What a subagent is, said after it started: its kind, and the model and
     * effort it runs on. Each field is sent only when it is known.
     */
    | { type: 'agent.identified'; agentId: string; agentType?: string; model?: string; effort?: string | null }
    /**
     * A file changed. `before` and `after` are bounded on the wire, so for
     * anything but a small edit they are a prefix of the text and not the
     * diff; the diff itself travels as `hunks` and the counts beside them,
     * computed before truncation (bw-vl3q.2).
     */
    | ({ type: 'diff'; toolCallId: string; path: string; before: string; after: string; line?: number } & Partial<EditChange>)
    | { type: 'todo'; items: TodoItem[] }
    /**
     * One image. `messageId` names the message it belongs to; `toolCallId`
     * names the call instead, for a tool that answered with an image rather
     * than with words -- a screenshot, a rendered chart, a page it fetched.
     * Exactly one of the two is set.
     */
    | { type: 'image'; messageId: string | null; toolCallId?: string; image: ImagePayload }
    | { type: 'image.compare'; messageId: string; comparison: ImageComparison }
    | { type: 'widget'; messageId: string; widget: ChatWidget }
    /**
     * A tool is asking to run. `parentToolCallId` is set when a SUBAGENT
     * raised the question, and names the call that started that subagent — the same
     * attribution every other line carries, so the question draws on the
     * subagent's own row and inside its own conversation instead of in the middle
     * of its owner's (docs/agent-workbench.md §8.2.7).
     *
     * Optional on the same terms as `message.started`: almost every question in
     * a chat is the main agent's own, and a field on every one of them is paid
     * a million times over.
     */
    | {
        type: 'ask.permission';
        askId: string;
        toolName: string;
        /** Set when the tool belongs to an MCP server. */
        mcp?: McpCall;
        input: Record<string, unknown>;
        title: string;
        options: AskOption[];
        question?: boolean;
        allowText?: boolean;
        secret?: boolean;
        href?: string;
        /** Why the agent needs it, in its own words. */
        reason?: string;
        parentToolCallId?: string;
      }
    | { type: 'ask.resolved'; askId: string; chosen: string; by?: typeof ANSWERED_BY_APP }
    | {
        type: 'question.requested';
        requestId: string;
        blocking: boolean;
        questions: QuestionField[];
        parentToolCallId?: string;
      }
    | {
        type: 'question.resolved';
        requestId: string;
        /** Null when the question was closed without an answer. */
        answers: QuestionAnswer[] | null;
      }
    | {
        type: 'plan.proposed';
        proposalId: string;
        markdown: string;
        actions: PlanAction[];
        parentToolCallId?: string;
      }
    | {
        type: 'plan.resolved';
        proposalId: string;
        status: Exclude<PlanStatus, 'proposed'>;
        actionId: string;
        feedback?: string;
      }
    | { type: 'cost'; cost: Cost }
    /**
     * How full the conversation is: the tokens the model was last sent, against
     * the window it has. A reader watching an agent work has no other way to
     * know it is about to be compacted, and being compacted mid-job is the one
     * thing that loses a session's own memory of what it was doing (bw-4wcd.4).
     */
    | { type: 'context'; used: number; window: number }
    /** Written by the retired board into older transcripts; read and ignored. */
    | { type: 'link.bead'; beadId: string; via: 'tool' | 'brief' | 'manual' }
    | { type: 'error'; message: string; fatal: boolean }
    /** A provider/service condition, already translated out of vendor vocabulary. */
    | { type: 'provider.message'; signal: ProviderMessageSignal }
    /**
     * A line the app says about the chat itself, not the agent's own words.
     *
     * It carries the family it is drawn as, because the app's own asides are
     * the one kind of system message whose meaning is not written anywhere else:
     * a note arrives sorted by the provider's adapter, and an aside has only
     * its sentence. One written before there were families is drawn as the app
     * speaking, which is what it is (bw-jkh2.5).
     */
    | { type: 'notice'; text: string; family?: MachineFamily; audience?: Audience }
    /**
     * Anything the machine says about ITSELF — compaction, a retry, a refusal,
     * a hook that failed, a mode that changed — and everything the driver had no
     * name for. Nothing the provider sends is dropped: a kind with no translation
     * arrives here rather than nowhere, which is what lost the manager's
     * `/compact` answer (docs/agent-workbench.md §8.2.4).
     *
     * `rank` decides the drawing and nothing else: `note` is a grey line always
     * on the page, `detail` is hidden until the user asks for everything. Both
     * are stored, because the log IS the transcript (§4).
     */
    | {
        type: 'note';
        noteId: string;
        rank: NoteRank;
        kind: string;
        text: string;
        body: string | null;
        /** What its switch is called in the message filter; its `kind` is read when absent. */
        label?: string;
        /** How the line is drawn. */
        family: MachineFamily;
        /**
         * Who this line is for.
         *
         * `rank` cannot carry the answer: it has two values, and a usage limit
         * filling up and a usage limit that has stopped their work are two
         * states of one kind that must land on different sides. The provider's
         * adapter has the state, so it settles both this and the family
         * (bw-iiv6, docs/agent-workbench.md §8.2.4).
         */
        audience: Audience;
      }
    /**
     * Retired legacy report marker kept so older chats still deserialize cleanly.
     */
    | { type: 'report.available'; project?: string; slug?: string }
    /**
     * Drop everything drawn so far; what follows replaces it.
     *
     * Sent once, when a chat's past is read again under a newer reading of the
     * record. A browser already showing the old copy would otherwise draw the
     * replacement underneath it and say everything twice (bw-1u1.27). Written to
     * the log like every other event, so a later replay from seq 0 meets it
     * first, with nothing to drop, and folds to the same transcript.
     */
    | { type: 'transcript.reset' }
  );

/**
 * What kind of background work the chat started (docs/agent-workbench.md §8.2.7).
 *
 * The SDK's own list of background work names four, and all four are work the
 * chat is waiting on: `subagent` is an agent given a brief, `command` is a shell
 * command left running, `watch` is something reporting back on a change, `run`
 * is a script that drives agents of its own. Anything the SDK invents later is
 * drawn as `subagent`, which is what most of them are.
 */
/**
 * One endpoint an agent can be pointed at.
 *
 * The user's question is never "which of five API types exist" — it is "am I
 * on the API I think I am". A chat run against Bedrock, a Vertex project, or a
 * proxy costs different money and answers to a different account, and until
 * this was read the screen said nothing about it at all (bw-t26l.20).
 */
export interface ApiProvider {
  providerId: string;
  supported: string[];
  required?: boolean;
  current: {
    apiType: string;
    baseUrl: string;
    /** The API the provider's own maker runs, at its own address. `false` is worth a chip. */
    ordinary?: boolean;
    /** That maker's API, at whichever address. */
    ownApi?: boolean;
  } | null;
}

export type AgentKind = 'subagent' | 'command' | 'watch' | 'run';

/** One agent of a workflow run. */
export interface WorkflowAgent {
  /** Names its transcript. Null until it starts. */
  id: string | null;
  label: string | null;
  /** The `index` of its phase, or null for an agent outside any phase. */
  phase: number | null;
  model: string | null;
  state: 'queued' | 'running' | 'done' | 'failed';
  /** Milliseconds since the epoch, or null while queued. */
  startedAt: number | null;
  seconds: number;
  tokens: number;
  calls: number;
  /** Its latest tool call. */
  doing: string | null;
  /** The start of its answer, or its error when it failed. */
  result: string | null;
}

/** The phases and agents of a workflow run (the `Workflow` tool). */
export interface WorkflowProgress {
  phases: { index: number; title: string | null }[];
  agents: WorkflowAgent[];
}

/**
 * Where a subagent or background task has got to.
 *
 * `waiting` is waiting on the user — a subagent that raised a permission ask —
 * and is the reason this is not a boolean: a row nobody is going to answer is
 * not a row that is working.
 */
export type AgentState = 'running' | 'waiting' | 'parked' | 'done' | 'failed' | 'stopped';

/**
 * The states a row never leaves: the work is over, however it went.
 *
 * Said once, here beside the states themselves, because three places have to
 * agree about it — the panel, which stops counting and starts keeping; and both
 * ways the conversation is folded, which refuse to let anything arriving
 * afterwards reopen a row that is over (bw-7ks.22.30).
 */
export const OVER: readonly AgentState[] = ['done', 'failed', 'stopped'];

/** Whether this row is over: it says what it ended with, and nothing moves it. */
export function isOver(state: AgentState): boolean {
  return OVER.includes(state);
}

/**
 * A way of steering one running subagent or background task
 * (docs/agent-workbench.md §8.2.7).
 *
 * `stop` and `park` are the provider's own controls and are exact: one ends that
 * agent alone, the other sends it to the background and hands the turn back —
 * drawn as Background, since nobody reading the row calls it parking. `say` is
 * a relay and nothing more — the typed words go to the chat that sent the agent,
 * naming which agent they are for, because that is the only road either provider
 * offers into one that is already running.
 */
export type AgentControl = 'stop' | 'park' | 'say';

/** How loudly a `note` is drawn. See the rank table in §8.2.4. */
export type NoteRank = 'note' | 'detail';

/**
 * Which of the six families a system message is drawn as — its colour and its
 * mark. The provider's adapter sorts every line it sends
 * (docs/agent-workbench.md §8.2.4).
 */
export type MachineFamily = 'stopped' | 'failed' | 'waiting' | 'memory' | 'background' | 'breathing';

/**
 * Who a system message is for.
 *
 * The families answer how bad a line is, and that is a different question from
 * whether the user has anything to do about it: a usage limit window opening
 * is news of a sort, and it is the machine's own news. Sorting by loudness
 * alone put most of what a chat drew by default on the user's screen for no
 * reason they could act on — the count and the run behind it are in
 * docs/agent-workbench.md §8.2.4, written down once (bw-6jq5).
 *
 * `you` is a line they would act on, chase, or has just caused. `machine` is the
 * chat's own bookkeeping. The provider's adapter says which one a line is.
 */
export type Audience = 'you' | 'machine';

/**
 * Set on a message whose words the provider's program wrote itself.
 *
 * A program talks in both voices of a chat: a sentence such as "You've hit your
 * limit" arrives as if the model had said it, and an interrupt or a command's
 * output arrives as if the user had typed it. The adapter knows its program's
 * sentences, so it marks them, and the message is drawn as a system message
 * instead (bw-iiv6.12, bw-iiv6.18).
 */
export interface SystemMessageText {
  kind: string;
  /** What its switch is called in the message filter; `kind` is read when absent. */
  label?: string;
  family: MachineFamily;
  audience: Audience;
  rank: NoteRank;
  text: string;
  body: string | null;
  /**
   * The condition the sentence states. While a provider message of that kind
   * is active the sentence is not drawn, so one fact is not said twice.
   */
  signal?: ProviderMessageKind;
}

/** The MCP server a call goes to, and the tool it calls there. */
export interface McpCall {
  server: string;
  method: string;
}

/** One call inside a call that carried several. */
export interface CarriedCall {
  name: string;
  input: Record<string, unknown>;
}

export type WbpEventType = WbpEvent['type'];

/** Commands the browser POSTs to /api/workbench/command. */
/**
 * One signed-in provider account.
 *
 * A profile is one directory containing one account's login, so a profile belongs
 * to exactly one provider: two accounts of one provider and one of another need
 * no pairing between them. The `system` profile is the directory the server
 * itself booted with — the account already signed into from a terminal — and
 * is the reason a fresh install has a working profile without creating one.
 */
export interface ProfileChoice {
  id: string;
  provider: Provider;
  name: string;
  system: boolean;
}

/** The profile id meaning "the directory the server booted with". */
export const SYSTEM_PROFILE = 'system';

/**
 * Whether an account is signed in, as the provider itself answers it.
 *
 * `unknown` is the third state and is not "signed out": a provider that is not
 * installed, or that did not respond, has told us nothing, and drawing that as
 * a signed-out account sends somebody to sign in to a program that is not
 * there.
 */
export interface ProfileStanding {
  signedIn: boolean;
  account: string | null;
  plan: string | null;
  /** What it was signed in with, where that is all the provider will say. */
  how: string | null;
  unknown: string | null;
}

/** A line a sign-in asks for, such as an API key. */
export interface SignInAsks {
  label: string;
  placeholder: string;
  /** Not shown while it is entered. */
  secret: boolean;
  /** Where the user gets one. */
  link?: { label: string; url: string } | null;
}

/** How far along a sign-in is (server/src/workbench/signin.rs). */
export interface SignInProgress {
  /**
   * `downloading` while Atelier fetches the program, which `said` then counts;
   * `starting` while the program is still coming up, `open-the-link` once
   * there is an address to open, `paste-the-code` while the provider waits for
   * the code the browser handed back, `verifying` from that code until it has
   * answered, `choose` while it waits for the answer to a question of its own,
   * then `signed-in` or `failed`.
   */
  state: 'downloading' | 'starting' | 'open-the-link' | 'paste-the-code' | 'verifying' | 'choose' | 'signed-in' | 'failed';
  url: string | null;
  /** The one-time code to type into the page, for the flow that uses one. */
  code: string | null;
  /** What the program waits for or verifies, where that is no code from the page. */
  asks?: SignInAsks | null;
  /** Why the last code was refused, while the program waits for another. */
  refused?: string | null;
  /** The question to answer, while the program waits for a choice. */
  choice?: { question: string; options: { answer: string; label: string }[] } | null;
  /** The last of what the program printed, for when the state is not enough. */
  said: string;
  standing: ProfileStanding | null;
}

/** Whose provider settings a command is about: one account's directory or one checkout. */
export type SettingsScope = { scope: 'account'; profileId?: string } | { scope: 'project'; projectPath: string; profileId?: string };

/** The file inside a scope that holds a value, by the id the provider's settings schema gives it. */
export type SettingsLayer = string;

/** Where an MCP server is defined, by the id the provider's adapter gives the place. */
export type McpSource = string;

/** A place a scope's MCP servers can be added to. */
export interface McpPlace {
  source: McpSource;
  label: string;
}

/** What can be done to an MCP server from here. */
export type McpAction = 'switch' | 'signIn' | 'signOut' | 'remove';

/** What `mcp.list` and each change to a server answer with. */
export interface McpServerList {
  servers: McpServer[];
  /** Where a new server can be added, the usual place first. */
  places: McpPlace[];
  elsewhere?: McpElsewhere[];
}

/** What `mcp.login` answers with. */
export interface McpSignInStarted {
  started: boolean;
  /** The page to sign in on, when the provider said it in time. */
  url?: string;
  /** The page gives a code, which `mcp.login.code` takes. */
  asksForCode?: boolean;
}

export interface McpServer {
  id: string;
  /** What a list calls it: the id without what the provider puts before a bundled server's name. */
  name: string;
  source: McpSource;
  /** Where it comes from, as its badge says it: `Account`, `Project`, the plugin it is bundled with. */
  from: string;
  actions: McpAction[];
  /** How the provider reaches it, for a server with no command or URL of its own. */
  via?: string;
  /** For a plugin's server: the plugin it comes with. */
  plugin?: string;
  path: string;
  enabled: boolean;
  /** Whether the user has approved a project's server, for a provider that asks. */
  approval?: 'approved' | 'pending' | 'rejected';
  transport: 'stdio' | 'http' | 'sse' | 'ws';
  /** Whether the provider holds a usable sign-in for a remote server. Absent for stdio. */
  auth?: 'signedIn' | 'notSignedIn' | 'expired';
  command?: string;
  args?: string[];
  url?: string;
  env?: Record<string, unknown>;
  headers?: Record<string, unknown>;
  /** The entry exactly as the file has it. */
  config: Record<string, unknown>;
  /** What the catalogue knows about it, matched by what starts it (bw-6ecp.16). */
  title?: string;
  description?: string;
  icon?: string;
  /** Where its source lives, when the catalogue knows. */
  repository?: string;
  /** A plugin's server the provider does not start because another entry starts the same one: that entry's name. */
  duplicateOf?: string;
  /** Why the provider does not start this server at all. */
  notLoaded?: string;
}

/**
 * A server one of this provider's other accounts defines.
 *
 * Each account keeps its own servers and a chat loads only the ones its own
 * account holds, so a server added on one account is simply absent on the
 * next. The panel names those, and offers to put one where it is wanted
 * (bw-6ecp.2).
 */
export interface McpElsewhere {
  account: string;
  accountName: string;
  server: McpServer;
}

/** A variable a catalogue server will not start without. */
export interface McpNeed {
  name: string;
  description?: string;
}

/**
 * One server in the catalogue: enough to draw a row a reader can choose from,
 * and enough to add it without their typing anything (bw-6ecp.6).
 */
export interface McpCatalogueEntry {
  /** The name it is added under. */
  id: string;
  title: string;
  description?: string;
  category?: string;
  icon?: string;
  repository?: string;
  /** Its name in the official registry, when it has one. */
  registryName?: string;
  needs?: McpNeed[];
  transport: 'stdio' | 'http';
  command?: string;
  args?: string[];
  url?: string;
  env?: Record<string, string>;
  /** It runs as a container, so it needs Docker on this computer. */
  container?: boolean;
}

export interface McpCategory {
  id: string;
  count: number;
}

/** What `mcp.catalogue` answers with. */
export interface McpCatalogue {
  entries: McpCatalogueEntry[];
  categories: McpCategory[];
  /** `curated` browsing, `registry` for a live search, `curated-only` when it could not be reached. */
  source: 'curated' | 'registry' | 'curated-only';
  unreachable?: string;
}

/** One plugin a marketplace offers, as the catalogue draws it (bw-6ecp.7). */
export interface OfferedPlugin {
  /** `name@marketplace`, which is what `plugin install` is given. */
  id: string;
  name: string;
  title: string;
  description?: string;
  category?: string;
  keywords?: string[];
  version?: string;
  author?: string;
  homepage?: string;
  marketplace: string;
  /** The `owner/repo` the marketplace was added from, when that is known. */
  origin?: string;
  /** The account has this marketplace already, so installing does not add it. */
  known: boolean;
  installed: boolean;
}

/** One shelf of the plugin catalogue, and how many plugins are on it. */
export interface PluginShelf {
  id: string;
  count: number;
}

export interface PluginCatalogue {
  entries: OfferedPlugin[];
  categories: PluginShelf[];
  marketplaces: PluginShelf[];
  /** A marketplace that could not be loaded, and why. */
  unreachable?: string[];
  /** The provider is still fetching its remote catalogue: only local marketplaces are offered for now. */
  refreshing?: boolean;
}

/** One command, skill or agent a plugin adds, and the line it describes itself with. */
export interface NamedPart {
  name: string;
  description?: string;
}

/** An MCP server a plugin starts, and what it runs or connects to. */
export interface BundledServer {
  name: string;
  transport: string;
  target?: string;
}

/** Everything a plugin adds when it is on. */
export interface PluginContents {
  commands: NamedPart[];
  skills: NamedPart[];
  agents: NamedPart[];
  hooks: string[];
  mcpServers: BundledServer[];
  apps: NamedPart[];
}

/** What `plugin.detail` answers with: the page a plugin opens to. */
export interface PluginDetail {
  id: string;
  name: string;
  title?: string;
  description?: string;
  longDescription?: string;
  version?: string;
  author?: string;
  homepage?: string;
  repository?: string;
  privacyPolicy?: string;
  terms?: string;
  license?: string;
  category?: string;
  keywords?: string[];
  marketplace?: string;
  /** The README, as written. */
  readme?: string;
  /** The folder the README was read from, so its relative links resolve. */
  readmeBase?: string;
  contents?: PluginContents;
  /** The plugin's own logo, as a file in its folder. */
  logo?: string;
  installed: boolean;
}

/** What `mcp.detail` answers with: the server's README, when it can be fetched. */
export interface McpDetail {
  readme?: string;
  unread?: string;
}

export type ExtensionKind = 'plugins' | 'marketplaces';

export interface ExtensionItem {
  id: string;
  name: string;
  description?: string;
  path: string;
  enabled?: boolean;
  version?: string;
  marketplace?: string;
  source?: 'user' | 'project';
  /** A marketplace's own address: the `owner/repo`, URL or path it was added from. */
  origin?: string;
  /** False for what the provider puts there itself, such as a marketplace it ships with. */
  removable?: boolean;
  /** The word for how it got there, when it is not removable. Without one it is `Built in`. */
  badge?: string;
}

export interface ExtensionKindList {
  kind: ExtensionKind;
  label: string;
  /** What to type to add one. Absent when they cannot be added by name. */
  add?: { title: string; what: string; placeholder: string };
  /** Why this account cannot add one, where others can. */
  cannotAdd?: string;
  /** The same for every account of this provider. */
  shared?: boolean;
  items: ExtensionItem[];
}

/** What `extensions.list` and each change to a plugin or marketplace answer with. */
export interface ExtensionList {
  kinds: ExtensionKindList[];
  /** The provider is still fetching its remote plugin catalogue: the list is what it knows without it. */
  refreshing?: boolean;
  /** The plugins belong to the account, so this scope only shows them. */
  fixed?: boolean;
}

/** Root access (`atelier sudo`): what a grant lists, as the root helper keeps it. */
export interface RootGrantPackages { install: string[]; reinstall: string[]; remove: string[] }
export interface RootGrantService { name: string; actions: string[] }
/** A passkey's signature over a grant's challenge; every field is base64url. */
export interface RootGrantAssertion {
  credentialId: string;
  authenticatorData: string;
  clientDataJSON: string;
  signature: string;
}

export type WbpCommand =
  | ConnectorCommand
  | { type: 'agent-files.list'; projectPath?: string; profileId?: string }
  | { type: 'agent-files.read'; path: string; projectPath?: string; profileId?: string }
  | { type: 'agent-files.write'; path: string; content: string; projectPath?: string; profileId?: string }
  | { type: 'agent-files.delete'; path: string; projectPath?: string; profileId?: string }
  | ({ type: 'provider-settings.read'; provider: Provider } & SettingsScope)
  | { type: 'mcp.catalogue'; search?: string }
  | ({ type: 'mcp.list'; provider: Provider } & SettingsScope)
  | { type: 'sudo.status'; id: string }
  // With a challenge instead of an assertion, the user approves with their
  // password, in the password window of the computer Atelier runs on.
  | { type: 'sudo.approve'; id: string; assertion: RootGrantAssertion }
  | { type: 'sudo.approve'; id: string; challenge: string }
  | { type: 'sudo.narrow'; id: string; packages: RootGrantPackages; services: RootGrantService[]; files: string[]; commands: string[][] }
  | { type: 'sudo.deny'; id: string }
  | { type: 'sudo.revoke'; id: string }
  | { type: 'sudo.undo'; id: string }
  | { type: 'sudo.keys' }
  // With no code, the server gets one through the system's password window.
  | { type: 'sudo.enroll'; code?: string; credentialId: string; publicKey: string }
  | { type: 'sudo.setup' }
  | { type: 'sudo.disable' }
  | ({ type: 'mcp.add'; provider: Provider; source: McpSource; id: string; config: Record<string, unknown> } & SettingsScope)
  | ({ type: 'mcp.remove'; provider: Provider; source: McpSource; id: string } & SettingsScope)
  | ({ type: 'mcp.set-enabled'; provider: Provider; source: McpSource; id: string; enabled: boolean } & SettingsScope)
  | ({ type: 'mcp.login'; provider: Provider; id: string } & SettingsScope)
  | ({ type: 'mcp.login.code'; provider: Provider; id: string; code: string } & SettingsScope)
  | ({ type: 'mcp.login.cancel'; provider: Provider; id: string } & SettingsScope)
  | ({ type: 'mcp.logout'; provider: Provider; id: string } & SettingsScope)
  | ({ type: 'extensions.list'; provider: Provider } & SettingsScope)
  | ({ type: 'plugin.set-enabled'; provider: Provider; id: string; enabled: boolean } & SettingsScope)
  | ({ type: 'plugin.install'; provider: Provider; id: string } & SettingsScope)
  | ({ type: 'plugin.uninstall'; provider: Provider; id: string } & SettingsScope)
  | ({ type: 'plugin.catalogue'; provider: Provider } & SettingsScope)
  | ({ type: 'plugin.detail'; provider: Provider; id: string } & SettingsScope)
  | { type: 'mcp.detail'; repository?: string }
  | ({ type: 'plugin.install-from-catalogue'; provider: Provider; id: string; origin?: string; known?: boolean } & SettingsScope)
  | ({ type: 'marketplace.add'; provider: Provider; source: string } & SettingsScope)
  | ({ type: 'marketplace.remove'; provider: Provider; name: string } & SettingsScope)
  | ({ type: 'provider-settings.write'; provider: Provider; layer: SettingsLayer; patch: Record<string, unknown> } & SettingsScope)
  | { type: 'provider-defaults.read'; provider: Provider; profileId?: string }
  | {
      type: 'provider-defaults.write';
      provider: Provider;
      kind: 'model' | 'effort' | 'permission' | 'autoApprove';
      /** Null leaves it to the provider again. */
      value: string | null;
      profileId?: string;
    }
  | { type: 'providers.list' }
  | { type: 'provider.authenticate'; provider: Provider; methodId: string }
  | { type: 'provider.logout'; provider: Provider }
  | { type: 'profiles.list'; provider: Provider }
  | { type: 'profile.create'; provider: Provider; name: string }
  | { type: 'profile.rename'; provider: Provider; profileId: string; name: string }
  | { type: 'profile.delete'; provider: Provider; profileId: string }
  | { type: 'profiles.standing'; provider: Provider }
  | { type: 'profile.signin.start'; provider: Provider; profileId: string }
  | { type: 'profile.signin.read'; provider: Provider; profileId: string }
  | { type: 'profile.signin.paste'; provider: Provider; profileId: string; code: string }
  | { type: 'profile.signin.cancel'; provider: Provider; profileId: string }
  | {
      type: 'session.start';
      projectId: string;
      projectPath: string;
      provider: Provider;
      /** Where this chat's workers run: set, the chat is an orchestrator. */
      workers?: WorkersChoice;
      /** The orchestrator chat starting this one as its worker. */
      parentSessionId?: string;
      /**
       * Where the chat will work: one of the project's worktrees, or a folder
       * inside one. Left off for a chat that works in the project itself,
       * which is what every chat did before there was anywhere else to send
       * one (bw-ov7a.2). The server refuses a directory that is neither the
       * project nor one of its worktrees.
       */
      cwd?: string;
      /**
       * Which account to run on. Left off for the system profile — the
       * directory the server booted with — which is every chat started before
       * profiles existed.
       */
      profileId?: string;
      /**
       * The name to make the chat under. The screen moves to the chat it is
       * starting at the click, and it can only do that if it is the one that
       * says what the chat is called (bw-akk9.1). Left off, the server names
       * it, which is what every caller outside this app does.
       */
      sessionId?: string;
      model?: string;
      permissionMode?: string;
      effort?: string;
    }
  /** `messageId` identifies the message for its whole life: the queued row and the recorded message both keep it. */
  | { type: 'prompt.send'; sessionId: string; messageId?: string; text: string; images?: ImagePayload[]; parts?: PromptPart[]; takeover?: boolean; workIn?: { new: true } | { path: string } }
  | { type: 'prompt.queue'; sessionId: string; messageId?: string; text: string; images?: ImagePayload[]; parts?: PromptPart[] }
  | { type: 'prompt.drop'; sessionId: string; queuedId: string }
  | { type: 'prompt.push'; sessionId: string; queuedId?: string; takeover?: boolean }
  | { type: 'ask.answer'; sessionId: string; askId: string; optionId: string; value?: string }
  | { type: 'question.answer'; sessionId: string; requestId: string; response: QuestionResponse }
  | { type: 'plan.respond'; sessionId: string; proposalId: string; response: PlanResponse }
  | { type: 'merge.answer'; sessionId: string; requestId: string; allow: boolean }
  | { type: 'session.stop'; sessionId: string; retractMessageId?: string }
  /** Interrupt the active turn; when `stop` is true, also halts the normalizer. */
  | { type: 'session.interrupt'; sessionId: string; stop?: boolean }
  | { type: 'session.stop-main'; sessionId: string }
  /**
   * End the chat itself: the agent is torn down and the row is marked `ended`.
   *
   * Nothing is deleted. The conversation stays in the list, stays readable, and
   * opens again on a click like any sleeping chat (the manager, 2026-08-25).
   * `session.stop` above is the other thing entirely — it cuts the answer in
   * flight and leaves the agent standing.
   */
  | { type: 'session.close'; sessionId: string }
  | { type: 'session.reload'; sessionId: string }
  | { type: 'session.rename'; sessionId: string; title: string }
  | { type: 'session.delete'; sessionId: string }
  /**
   * A new chat with this one's transcript up to a point, on its provider or
   * another. `at` is a message: a reply is kept, a message of the user is not,
   * because it is theirs to write anew. Without `at`, the whole chat. The
   * source is left as it is, working or not. Answers the new chat, as `id`.
   */
  | { type: 'session.fork'; sessionId: string; at?: string; provider?: Provider; profileId?: string }
  /**
   * Steering ONE subagent or background task, never the chat it belongs to
   * (docs/agent-workbench.md §8.2.7). `agentId` is the row's own id.
   *
   * `agent.say` is a relay: the sidecar sends the chat a turn naming which
   * agent the words are for, and records on the row that this is what it did.
   */
  | { type: 'agent.stop'; sessionId: string; agentId: string }
  | { type: 'agent.park'; sessionId: string; agentId: string }
  | { type: 'agent.say'; sessionId: string; agentId: string; text: string }
  /** Both act on the session that is open, not on the next one (§8.2.3). */
  | { type: 'session.mode'; sessionId: string; mode: string }
  /**
   * The app approves the chat's tool requests itself. A setting of its own,
   * so it holds in any permission mode, plan mode included (bw-q8ehk.1).
   */
  | { type: 'session.auto-approve'; sessionId: string; on: boolean }
  | { type: 'session.workers'; sessionId: string; workers: WorkersChoice | null }
  /** What an account offered last, for the models a chat's workers start on.
   *  A workflow, which has no chat, names its project instead. */
  | { type: 'workers.models'; sessionId: string; provider: Provider; profileId?: string | null }
  | { type: 'workers.models'; projectId: string; projectPath: string; provider: Provider; profileId?: string | null }
  /** The efforts are those of `model`, or of the model the account starts on. */
  | { type: 'provider.models'; provider: Provider; profileId?: string | null; projectPath?: string; model?: string }
  | { type: 'session.model'; sessionId: string; model: string }
  | { type: 'session.effort'; sessionId: string; effort: string }
  /** A `provider` other than the chat's own moves the chat to that provider. */
  | { type: 'session.profile'; sessionId: string; profileId: string; provider?: Provider }
  | { type: 'session.collaboration-mode'; sessionId: string; mode: string }
  | { type: 'session.config-option'; sessionId: string; configId: string; value: boolean | string }
  | {
      /**
       * Open a chat for reading: give a conversation begun elsewhere an id, read
       * its past into the log, and start NOTHING. The agent is woken by the
       * first message sent to it (docs/designs/app-shell.md §1.9).
       */
      type: 'session.open';
      /** Ours when the app ran it; otherwise the provider's own id. */
      sessionId?: string;
      externalId?: string;
      provider: Provider;
      projectId: string;
      projectPath: string;
      title?: string | null;
      cwd?: string | null;
      lastActiveAt?: string;
      /** The newest human message, distinct from provider/file activity. */
      lastSpokeAt?: string | null;
    }
  | {
      type: 'session.resume';
      /** Ours when the app ran it; otherwise the provider's own id. */
      sessionId?: string;
      externalId?: string;
      provider: Provider;
      projectId: string;
      projectPath: string;
    }
  | {
      type: 'session.move';
      sessionId: string;
      cwd?: string;
      newWorktree?: { branch: string; name?: string };
      whenIdle?: boolean;
    }
  | { type: 'session.restoreFolder'; sessionId: string; branch: string }
  | { type: 'worktrees.list'; projectPath?: string; sessionId?: string }
  | { type: 'worktree.measure'; projectPath: string; path: string }
  | { type: 'worktree.delete'; projectPath: string; path: string; force?: boolean };

/**
 * One offer in the restore list. `sessionId` is null for a chat this app never
 * ran — a session begun elsewhere, listed by the provider's own session index.
 */
export interface RestoreRow {
  sessionId: string | null;
  externalId: string | null;
  provider: Provider;
  model?: string | null;
  /** What the conversation is called, in the provider's own words. */
  title: string | null;
  /**
   * What to call it on screen, which is never nothing.
   *
   * The server settles this for every row it sends (server, `notice::naming`):
   * the title if it has one, otherwise the folder it is working in, otherwise
   * the agent running it. Every screen that lists chats used to write
   * `?? 'Untitled chat'` for itself instead, and the tray drew rows that named
   * nothing anybody could act on (bw-altj). Draw this, not `title`.
   */
  name: string;
  lastActiveAt: string;
  /**
   * When the USER last said something here, which is a different question
   * from when anything last happened.
   *
   * `lastActiveAt` moves for everything an agent does — a reply, a line of
   * thinking, a question about a tool — so rows shuffle under the manager's
   * cursor while three agents write, and the chat they are actually talking in
   * slides away from them (bw-zhs9). This one moves only when they speak.
   *
   * When nothing can say — a chat they have never typed into, or one whose record
   * holds nothing of their within reach of its end — the sidecar puts
   * `lastActiveAt` here, so a row is always orderable and the ones nothing is
   * known about behave exactly as the list behaves today. Absent altogether on
   * a row the browser built for itself out of the live stream.
   */
  lastSpokeAt?: string | null;
  state: SessionState;
  origin: 'app' | 'terminal' | 'watcher';
  /**
   * Who began it, as its provider's own record says. `agent` is a chat another
   * chat started to do a task, and the list withholds those until the
   * switch asks for them (§6.3.1). Null until the record has been read for it,
   * and `unknown` when only the adapter names it — neither is a reason to hide
   * a saved chat (bw-p61.17).
   */
  begunBy?: 'person' | 'agent' | 'unknown' | null;
  projectId: string | null;
  cwdHint: string | null;
  /** The directory it ran in, by its own name — a worktree's is the worktree. */
  folder: string | null;
  branch: string | null;
  /**
   * This conversation is open in another live process of its provider right
   * now, in a terminal or another host.
   *
   * Separate from `state` on purpose. `state` is what this app's own driver
   * knows and it is what the click on a row acts on (§6.3.3); a chat running
   * in a terminal has no driver of ours attached and is `dormant` in every
   * sense this app can act on, while being the least idle thing in the list.
   * Overloading `state` with it would arm the wake-on-click path against a
   * process that is already awake.
   *
   * Answered by the sidecar, which reads the tool's own per-process marker
   * files and the process table (workbench/src/running.ts, bw-dmxj.3). Absent
   * on a row the browser built for itself out of the live stream: those are
   * sessions this app is driving, which it already knows everything about.
   */
  runningElsewhere?: boolean;
  /**
   * What that program says it is doing, when one holds it: the row draws the
   * same moving mark as a chat of our own, in the same place, rather than a
   * word that means only "occupied" (bw-96is). Absent for the same reasons
   * `runningElsewhere` is.
   */
  externalSession?: ExternalSession | null;
  /**
   * Our own driver's word for what this chat is doing, and when it started —
   * the two halves of the mark the chat's own bar draws.
   *
   * On the row for the same reason the external session's are: the list
   * derives one state (chat-state.ts) and needs all of its inputs. Without
   * these a chat of ours read "Thinking" with no clock on the list and
   * "Pulling the branch apart 2m 14s" in the bar above it, which is two screens
   * disagreeing about a chat the user sees at the same time (bw-96is.31).
   * Absent for the same reasons `runningElsewhere` is, and also on a row with
   * no driver of ours attached, such as a chat in an external session.
   */
  activity?: string | null;
  /**
   * What it is doing, in the words of its own call — the command in flight.
   * Absent when its standing carries nothing beyond itself, which is how every
   * row written before there was anything to add reads (bw-xfb4).
   */
  activityDetail?: string | null;
  /**
   * The call in flight, for the row to say in the same words the call's own
   * card says it (bw-gci9). Absent on a row whose standing named none.
   */
  activityCall?: RanCall | null;
  /** When that began, ISO, for the count beside the word. */
  busySince?: string | null;
  /** The orchestrator chat that started this one as its worker. */
  parentSessionId?: string | null;
  /** Where this chat's workers run; set on an orchestrator chat. */
  workers?: WorkersChoice | null;
}

/** The user's choice of where an orchestrator chat's workers run. */
export interface WorkersChoice {
  provider: Provider;
  profileId?: string | null;
  model?: string | null;
  effort?: string | null;
}

/**
 * What an open chat says about itself beyond what it is saying right now
 * (`GET /api/workbench/session/<id>`): which cards it has worked on, and where
 * it is working. The cards come from the board, which is the record of who
 * touched what, so a chat begun in a terminal carries them too.
 */
export interface SessionFacts {
  sessionId: string;
  /** Where the conversation was originally created; immutable across resumes. */
  origin: 'app' | 'terminal' | 'watcher';
  /** The immutable coding-agent implementation that owns this conversation. */
  provider: Provider;
  /**
   * The provider's own id for this conversation, which is what says whether the
   * chat on the screen is open in a live external process; the
   * running set is named in the provider's ids, not ours (bw-dmxj.6).
   */
  externalId: string | null;
  /**
   * Whether this conversation was open in another live process when the chat
   * was opened.
   *
   * The same truth arrives on the app-wide stream, but a beat later, and the
   * message input has to refuse from the first frame it draws: a message sent in
   * that gap wakes a SECOND agent on the conversation, which is the whole thing
   * the box is there to prevent (bw-dmxj.8). The stream then keeps it current —
   * this says only what was true at open.
   */
  runningElsewhere: boolean;
  /**
   * What the external program says it is doing, when there is one — the same
   * reading the app-wide stream carries, said here so a chat opened by its own
   * address draws a moving mark from its first frame instead of a beat later
   * (bw-96is).
   */
  externalSession: ExternalSession | null;
  title: string | null;
  cwd: string | null;
  folder: string | null;
  branch: string | null;
  /** The project the chat belongs to. */
  projectPath?: string;
  /** The chat's folder has been removed, as a worktree deleted from under it is. */
  folderMissing?: boolean;
  /** The branch that folder most likely had, to make it again on. */
  restoreBranch?: string | null;
  /** The page of this app that the chat is about, to go back to. */
  page?: { title: string; href: string } | null;
}

/**
 * One frame of the app-wide stream (the `workbench` feed of `/api/live`).
 *
 * A snapshot first, so a browser that connects in the middle of the day knows
 * every session's state without replaying its whole transcript, then the events
 * themselves. One envelope rather than named SSE events, so a reader needs one
 * handler (docs/agent-workbench.md §8.6).
 */
export type WatchFrame =
  | { kind: 'snapshot'; sessions: (SessionSummary & { activity: string; activityDetail?: string; activityCall?: RanCall | null; busySince?: string | null })[] }
  /** A chat that was just started, or that has another title. */
  | { kind: 'opened'; session: SessionSummary & { activity: string; activityDetail?: string; activityCall?: RanCall | null; busySince?: string | null } }
  /** One chat's row as it stands, after a batch of its history was imported. */
  | { kind: 'row'; session: SessionSummary & { activity: string; activityDetail?: string; activityCall?: RanCall | null; busySince?: string | null } }
  /**
   * Every conversation open in a live external process right now, by the tool's own
   * id for it, each with what that process says it is doing — sent once when
   * the stream opens and again whenever the set or what any of them is doing
   * changes. Unlike the other frames this is not about sessions this app
   * drives: a chat being typed at in a terminal has no row in our store to
   * carry an event, and it is exactly the chat the user is looking for
   * (bw-dmxj.5). The whole set each time, because it is small — one entry per
   * running chat on the machine — and a set is unambiguous where a
   * started/stopped pair after a missed frame is not.
   */
  | { kind: 'running'; sessions: ExternalSession[] }
  /**
   * The tools' own session folders have changed — a conversation written that
   * this app did not write, or one of them added to. A bare word, said no more
   * than once a second however hard an agent is typing: it means ask for the
   * list again, and it carries no rows, because `restoreList` is the one place
   * that builds them (workbench/src/outside.ts, bw-uivp.1).
   *
   * `folders` names the working directories the writing happened in, so a
   * screen showing one project can tell a word about its own work from one
   * about somebody else's — this machine runs agents in many projects at once
   * and the unscoped word cost every open list a full rebuild four times in
   * twelve idle seconds. Empty, or absent, means the sidecar could not place
   * the writing: then the word is for everyone, because an extra fetch is the
   * cheaper mistake (bw-uivp.4).
   */
  | { kind: 'outside'; folders?: string[] }
  /**
   * What the ACCOUNT has spent of its plan — the five-hour window, the week,
   * and what is behind them.
   *
   * On this stream rather than in a poll of the screen's own, because the
   * figure belongs to nobody's chat: the sidecar reads it on a beat of its own
   * and says it to every page at the same moment, so a chat sitting silent
   * shows the same number as the one being worked in (plan-usage.ts, bw-dmoe).
   */
  | { kind: 'usage'; provider: Provider; profile?: string | null; usage: PlanUsage }
  /** The accounts stopped at their stop level, by `provider/profile`, with
   *  the level each stopped at. Sent on connect and on every change. */
  | { kind: 'usage-stop'; stopped: Record<string, number> }
  | { kind: 'event'; event: WbpEvent };

/** A chat that touched a card, as the card's own side of the join lists it. */
export interface LinkedChat {
  sessionId: string;
  title: string | null;
  /** What to call it, settled by the server (server, `notice::naming`). */
  name: string;
  provider: Provider | null;
  lastActiveAt: string | null;
  projectId: string | null;
}

/** A row in the chat sidebar / restore list. */
/**
 * A call as the wire named it: the tool it was made against and the arguments
 * it was given.
 *
 * Enough for the screen to say the call in its own words — the one classifier
 * every card in a transcript is drawn through (`tool-call-summary.ts`). Strings
 * arrive truncated: this ends up on one line of a status, and a `Write` call's
 * argument is a whole file.
 */
export interface RanCall {
  name: string;
  input: Record<string, unknown>;
  mcp?: McpCall;
  carries?: CarriedCall[];
}

export interface SessionSummary {
  id: string;
  provider: Provider;
  externalId: string | null;
  projectId: string;
  projectPath: string;
  cwd: string;
  model: string | null;
  permissionMode: string;
  effort?: string | null;
  collaborationMode?: string | null;
  title: string | null;
  /**
   * What to call it, settled by the server's one rule: the user's own name,
   * else the project's chat name template, else the title or folder
   * (server, `chat_name`). Absent from an older server.
   */
  name?: string;
  state: SessionState;
  createdAt: string;
  lastActiveAt: string;
  /**
   * When the user last sent a message into this chat, as the sidecar's own
   * store recorded it. Absent for a chat they have never sent into from here —
   * one begun in a terminal, or one only ever read (bw-zhs9).
   */
  lastSpokeAt?: string | null;
}

/**
 * The model picker's own top row: not a model, but "whatever the provider would
 * have picked". The SDK's model list carries it, the header shows it for a chat
 * nobody has pinned a model to, and choosing it takes the model key out of the
 * owner's settings rather than writing this word into them.
 */
export const PROVIDER_DEFAULT_MODEL = 'default';

/**
 * A fresh v4 UUID, for anything the browser names itself: a chat about to be
 * started, a message about to be sent, a confirmed attempt.
 *
 * `crypto.randomUUID` exists only on a secure page, and this app is opened over
 * plain HTTP from a phone on the same network (bw-8ig7), where calling it throws
 * and the action silently does nothing. `getRandomValues` is there on any page.
 * The shape is a v4 UUID because that is what the server makes for itself.
 */
export function newId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/**
 * The command that starts a chat, given where it is to work.
 *
 * A function rather than an object built at the call site because the one
 * decision in it is worth stating once and proving once: a chat working in the
 * project itself sends no directory at all, so a project whose worktrees the
 * app cannot see, or one that is no repository, starts chats exactly as it
 * always has. Only a chat being sent somewhere else carries a `cwd`, and the
 * server holds that to being this project's (bw-ov7a.2).
 */
export function startingChat(
  projectId: string,
  projectPath: string,
  provider: Provider,
  workingIn?: string | null,
  /** The account to run on. Left off, and for the system profile, the chat
   *  runs on the directory the server booted with. */
  profileId?: string | null,
  /** The name the chat is to be made under, when the screen has already moved
   *  to it. Left off, the server names it. */
  sessionId?: string,
  /** Where the chat's workers run, for an orchestrator chat. */
  workers?: WorkersChoice | null,
): Extract<WbpCommand, { type: 'session.start' }> {
  const command: Extract<WbpCommand, { type: 'session.start' }> = {
    type: 'session.start',
    projectId,
    projectPath,
    provider,
  };
  if (sessionId) command.sessionId = sessionId;
  const where = workingIn?.replace(/\/+$/, '');
  if (where && where !== projectPath.replace(/\/+$/, '')) command.cwd = where;
  if (profileId && profileId !== 'system') command.profileId = profileId;
  if (workers) command.workers = workers;
  return command;
}

/**
 * The folder a chat ran in, as a chip: the directory's own name, which for a
 * separate copy of a project is that copy's name and otherwise the project's.
 * Both sides read it — the sidecar when it builds a row, the screen when it
 * builds one for a chat that has only just started.
 */
export function folderOf(cwd: string | null): string | null {
  if (!cwd) return null;
  const name = cwd.replace(/\/+$/, '').split('/').pop();
  return name ? name : null;
}

/**
 * The later of two times a chat was last active, as an ISO string.
 *
 * A chat this app has driven carries two dates: the one our own log wrote, and
 * the one the tool's session index carries for the same conversation. They part
 * company the moment somebody works in that chat somewhere else — the index
 * moves and our log does not — and taking ours alone froze such a chat at the
 * last time the app happened to look at it, which sank it to the bottom of a
 * list ordered by date (bw-dmxj). Both are the same clock, so the later one is
 * simply the truer one.
 */
export function laterOf(mine: string, theirs: string | null | undefined): string {
  if (!theirs) return mine;
  return theirs.localeCompare(mine) > 0 ? theirs : mine;
}

/**
 * The clock the list runs on: when the user themselves last spoke in a chat, or
 * failing that when anything last happened in it.
 *
 * Every row has one. A chat they have never typed into, one whose record holds
 * nothing of their within reach, and a row an older sidecar built before the
 * second clock existed all fall back to `lastActiveAt` and behave exactly as
 * the whole list behaved before (bw-zhs9).
 *
 * Read it in the two places that decide where a row SITS — the order and the
 * day over the row — because they must be one clock. Order by one and head by
 * another and a row lands in a day it is not dated for.
 *
 * The time printed on the row is deliberately not this clock. That one answers
 * "when did anything last happen here", which is what a reader wants of a chat
 * whose agent is working while they wait; where the row sits still answers "when
 * did they last speak", so that work does not shuffle the list under their cursor
 * (bw-t26l.22).
 */
export function whenHeSpoke(row: RestoreRow): string {
  return row.lastSpokeAt ?? row.lastActiveAt;
}

/**
 * The later of two answers to "when did they last speak", either of which may be
 * silence.
 *
 * Silence is not a time and must not become one. A row whose clock is unknown
 * falls back to when anything last happened in it, and that fallback moves; if
 * silence were written down here as the moment we happened to ask, the row
 * would freeze at that moment while the chat carried on (bw-zhs9).
 */
export function laterSpoke(ours: string | null | undefined, theirs: string | null | undefined): string | null {
  if (!ours) return theirs ?? null;
  return laterOf(ours, theirs);
}

/**
 * The order of the restore list: chats somebody is working in right now, then
 * everything else, each half by the last time they spoke in it.
 *
 * Date alone is the wrong order for this list. It answers "what happened most
 * recently", and the user's question is "where is the work" — a chat that has
 * been running for an hour writes no more often than one that was read a minute
 * ago, and the list draws only a screenful, so the running one was not merely
 * lower down, it was not drawn at all.
 *
 * "What happened last" is the wrong clock for the half below, too. Every reply,
 * every line of thinking, every question about a tool moved a row, so three
 * agents at work shuffled the list under the manager's cursor and the chat they
 * was talking in slid away from them mid-sentence. The rows go by when THEY last
 * spoke instead: a chat whose agent has been writing for ten minutes sits
 * exactly where it sat before the agent started, and only a message they send
 * carries a chat to the top (bw-zhs9).
 *
 * Both sides sort: the sidecar when it builds the list, the screen again after
 * the live stream has added to it.
 */
export function byWhatIsWorking(a: RestoreRow, b: RestoreRow): number {
  if (!!a.runningElsewhere !== !!b.runningElsewhere) return a.runningElsewhere ? -1 : 1;
  return whenHeSpoke(b).localeCompare(whenHeSpoke(a));
}

// Compile-time bidirectional parity between Rust (`protocol-wire.generated.ts`)
// and TypeScript (`WbpCommand`, `WbpEvent`, `WatchFrame`). Any drift fails `tsc`.
type AssertExact<A, B> = [Exclude<A, B>, Exclude<B, A>] extends [never, never] ? true : never;
export const _WIRE_PARITY: {
  commands: AssertExact<WbpCommand['type'], WireCommandType>;
  events: AssertExact<WbpEvent['type'], WireEventType>;
  watchFrames: AssertExact<WatchFrame['kind'], WireWatchFrameKind>;
} = {
  commands: true,
  events: true,
  watchFrames: true,
};
