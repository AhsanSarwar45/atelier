/**
 * A conversation, and the one pass that builds it.
 *
 * The transcript is a fold over the event log. It lives apart from the React
 * hook that used to hold it so the sidecar can run the very same fold: opening
 * a chat used to hand the browser every event ever recorded — three and three
 * quarter megabytes for the longest chat on this machine, of which four
 * hundredths were still on the screen, the rest wiped by a later
 * `transcript.reset` — and the browser folded all of it before drawing a word.
 * The sidecar folds it once now and sends what it built (bw-uiyz.4).
 *
 * `reduce` is the live tail: one event onto a drawn conversation, handing back
 * a fresh array so React sees a change, and leaving every untouched item's
 * identity alone so the remembered rows in transcript-rows.tsx stay put.
 * `foldAll` is the whole log at once: one look over the conversation rather
 * than one per event, which is what makes replaying thousands of events cost
 * what the conversation is rather than what the log is.
 *
 * Design: docs/agent-workbench.md §4.
 */
// With its extension, which is not a style: this file is read two ways. The
// browser's build resolves it either way; the sidecar is Node running the
// TypeScript as it stands, and Node resolves the exact filename or nothing —
// so a bare `./protocol` here kills the sidecar on launch, forever, and no
// chat opens at all (bw-7ks.22.35). Type-only imports are erased and never
// meet Node, which is why the ones below can be spelled the short way.
import { isOver, SYSTEM_PROFILE } from './protocol.ts';
import { currentProviderMessages, type ProviderMessageSignal } from './provider-messages.ts';

import type { ChatWidget } from './chat-widgets';
import type { EditChange } from './line-diff';
import type {
  AgentControl,
  AgentDefinition,
  AgentKind,
  AgentState,
  ANSWERED_BY_APP,
  ApiProvider,
  AskOption,
  Audience,
  CarriedCall,
  Provider,
  CommandInfo,
  CollaborationModeChoice,
  Cost,
  EffortChoice,
  ExecutionContext,
  QueuedMessage,
  ImagePayload,
  ImageComparison,
  MachineFamily,
  SystemMessageText,
  McpCall,
  MessageFrom,
  ModelChoice,
  NoteRank,
  PlanAction,
  PlanStatus,
  QuestionAnswer,
  QuestionField,
  RanCall,
  SessionConfigOption,
  SessionState,
  TerminalRun,
  TodoItem,
  WbpEvent,
  WorkersChoice,
  WorkflowProgress,
} from './protocol';

export interface TranscriptMessage {
  kind: 'message';
  id: string;
  role: 'user' | 'assistant';
  text: string;
  images: ImagePayload[];
  comparisons?: ImageComparison[];
  widgets?: ChatWidget[];
  done: boolean;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  /** Epoch milliseconds when a queued user prompt was originally written. */
  writtenAt?: number;
  /** Set when a subagent said this — the row nests under the call that started it. */
  parentId: string | null;
  /**
   * Set when this app's own composer wrote the message. The transcript reads a
   * user row's provenance from here rather than guessing it from the words, so
   * a message that happens to open like one of the SDK's own notes is still
   * drawn as their (bw-oamr.1).
   */
  composedHere?: boolean;
  /**
   * Set when Atelier itself sent the message (a workflow stage, an answer to a
   * task or proposal, a worker's report): what kind of sender, and a short
   * label for it. Drawn as one automated-message row, not as their message.
   */
  from?: MessageFrom;
  /** Set on the row that draws a presenter call's widgets: that call's id (bw-yh4nu). */
  presentedBy?: string;
  /** Set when the provider's program wrote these words, so they draw as a system message. */
  machine?: SystemMessageText;
  execution?: ExecutionContext;
}

export type { MessageFrom };

/** What the agent worked out on its way to an answer, as it arrived. */
export interface TranscriptThinking {
  kind: 'thinking';
  id: string;
  text: string;
  done: boolean;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  /** Set when a subagent was working this out, not the agent you are talking to. */
  parentId: string | null;
  execution?: ExecutionContext;
}

export interface TranscriptTool {
  kind: 'tool';
  id: string;
  name: string;
  title: string;
  status: 'running' | 'ok' | 'failed';
  /** How long it has been running, as the provider counts it. */
  seconds: number;
  /**
   * When the call began and ended, ms since the epoch, as the record dates
   * them; 0 when it does not say, and `endedAt` 0 while it runs. The live
   * count reads the first, so a reload does not start it again from nothing,
   * and a finished card reads both to say how long it took (bw-iavgo.1).
   * Optional because a row an older build stored carries neither.
   */
  startedAt?: number;
  endedAt?: number;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  /**
   * What the subagent this call started is doing NOW, in its own words. Null on
   * every other kind of call, and on a subagent call until the first summary
   * arrives (bw-7ks.22.2).
   */
  summary: string | null;
  /** Set when a subagent made this call — the row nests under that call. */
  parentId: string | null;
  execution?: ExecutionContext;
  /**
   * The change, with what the server worked out about it before the wire cut
   * the text: the changed lines and how many there were (bw-vl3q.2). A row
   * built from an older stored event carries only the three it always did.
   */
  diff: ({ path: string; before: string; after: string; line?: number } & Partial<EditChange>) | null;
  /** What it was asked to do, and what it printed. Both open on the row's own click. */
  input: Record<string, unknown>;
  output: string | null;
  /** The opening window carries the readable title, not the potentially huge
   * body. The body is asked for only when this row is opened. */
  detailsDeferred?: boolean;
  /** What the call answered with, when it answered with an image rather than
   * with words. A screenshot tool's whole answer used to be dropped: the row
   * said it succeeded and showed nothing (bw-t26l.20). */
  images?: ImagePayload[];
  media?: ImagePayload[];
  /** The widgets the presenter printed, when this call ran it. Read by the
   * server before the output was cut; drawn as a row of their own after the
   * call, so the agent need not paste them (bw-yh4nu). */
  presented?: ChatWidget[];
  /** What ACP itself said this call is, when no rule here recognises its name. */
  acpKind?: string | null;
  /** The MCP server this call goes to, and the tool it calls there. */
  mcp?: McpCall;
  /** What each call was, when this one carried several. */
  carries?: CarriedCall[];
  /** The files this call says it touched, and where in them. */
  locations?: { path: string; line?: number | null }[];
  /**
   * The command this call is running, when the call IS a command.
   *
   * Set only for a terminal this app owns, which is ACP's own way of running a
   * shell (`terminal/create`). The row draws a terminal from it rather than a
   * paragraph of output, and it carries the exit code, so the row can say how
   * the command ended without any provider having to remember to say so.
   */
  terminal?: TerminalRun;
  /** Classification survives deferred tool bodies so the collapsed row keeps
   * the same category, colour and icon as a live row. */
  ranKind?: import('@/workbench/tool-call-summary').RanKind;
  ranGrave?: boolean;
  /** The name of the subagent this call addresses by id, stamped by the server. */
  addressee?: string;
}

/**
 * A line about the chat's own machinery rather than the agent's words.
 *
 * `rank` decides how loudly: `note` is always on the page in grey, `detail`
 * waits until the user asks for everything (docs/agent-workbench.md §8.2.4).
 */
export interface TranscriptNote {
  kind: 'note';
  id: string;
  rank: NoteRank;
  /** The provider's own name for this kind of message. */
  noteKind: string;
  text: string;
  body: string | null;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  /** What its switch is called in the message filter; `noteKind` is read when absent. */
  label?: string;
  /** How it is drawn and who it is for, settled by the provider's adapter (bw-iiv6). */
  family: MachineFamily;
  audience: Audience;
}

export interface TranscriptAsk {
  kind: 'ask';
  id: string;
  toolName: string;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  /** The MCP server the tool belongs to, when it belongs to one. */
  mcp?: McpCall;
  title: string;
  options: AskOption[];
  question?: boolean;
  allowText?: boolean;
  secret?: boolean;
  href?: string;
  /** Why the agent needs it, in its own words. */
  reason?: string;
  chosen: string | null;
  /**
   * Who pressed the button. Absent for every card the user answered themselves,
   * which is all of them outside the app's own permission mode. The card reads
   * it so an answer the app gave is never drawn as one they gave
   * (`ANSWERED_BY_APP`, bw-0z25.1).
   */
  chosenBy?: typeof ANSWERED_BY_APP;
  /**
   * The call that sent the agent which raised this question, or null when the
   * chat's own agent raised it. Named `parentId` because that is what every
   * other row calls it — it is what the agent's own pane reads to find the
   * questions that belong to it (docs/agent-workbench.md §8.2.7).
   */
  parentId: string | null;
  /**
   * What that subagent was started to do, as its row says it — joined here once,
   * when the question arrives, so a card in the middle of the conversation
   * names the agent that raised it instead of reading as the chat's own.
   */
  askedBy: string | null;
}

export interface TranscriptQuestion {
  kind: 'question';
  id: string;
  blocking: boolean;
  questions: QuestionField[];
  answers: QuestionAnswer[] | null;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  askedAt?: number;
  /**
   * Closed with no answer: the user sent a message instead, or the turn
   * stopped. Without it a closed question read as one still open, and its
   * form stayed on screen asking for an answer nobody would take (bw-1duw.1).
   */
  unanswered?: boolean;
  parentId: string | null;
  askedBy: string | null;
  execution?: ExecutionContext;
}

export interface TranscriptPlan {
  kind: 'plan';
  id: string;
  markdown: string;
  actions: PlanAction[];
  status: PlanStatus;
  actionId: string | null;
  feedback: string | null;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  askedAt?: number;
  parentId: string | null;
  askedBy: string | null;
  execution?: ExecutionContext;
}

export interface TranscriptNotice {
  kind: 'notice';
  id: string;
  text: string;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  /** Which family it is drawn as; absent on a chat recorded before there were families. */
  family?: MachineFamily;
  /** Who it is for; absent on a chat recorded before there were audiences (bw-6jq5). */
  audience?: Audience;
}

export interface TranscriptProviderMessage {
  kind: 'provider_message';
  id: string;
  /** Epoch milliseconds when this item was created. */
  at?: number;
  signal: ProviderMessageSignal;
}

export type TranscriptItem =
  | TranscriptMessage
  | TranscriptThinking
  | TranscriptTool
  | TranscriptAsk
  | TranscriptQuestion
  | TranscriptPlan
  | TranscriptNote
  | TranscriptNotice
  | TranscriptProviderMessage;

/**
 * One subagent or background task the chat started, as the panel draws it
 * (docs/agent-workbench.md §8.2.7).
 *
 * It is kept apart from the conversation rather than as another item in it,
 * because it is not something that was said: a subagent started ten minutes ago
 * is a row whose numbers are still moving, and a row that moves cannot be a
 * line in a transcript that only ever grows at the bottom.
 *
 * `startedAt` is when the chat started it, so a row can count its own seconds
 * between the SDK's reports; `seconds` is the SDK's own count, which is the one
 * that is right when the two disagree.
 */
export interface SubagentRow {
  id: string;
  /** The call that started it, where there was one. A subagent's row opens onto it. */
  toolCallId: string | null;
  /** Stable recursive ownership, when the provider exposes it. */
  execution?: ExecutionContext;
  kind: AgentKind;
  what: string;
  agentType: string | null;
  model: string | null;
  /** The reasoning effort it runs at, or null until anything has said. */
  effort?: string | null;
  state: AgentState;
  /** Milliseconds since the epoch, from the event that started it. */
  startedAt: number;
  /** How long the SDK says it has been going. */
  seconds: number;
  tokens: number;
  calls: number;
  /** Its own last present-tense line, or null until it has said one. */
  doing: string | null;
  /** Its last word, kept once it is finished. */
  result: string | null;
  /**
   * Words the user typed FOR this agent, in the order they were typed.
   *
   * They were not delivered to it — nothing can — they were said to the chat
   * that sent it, naming it. Kept so the row can say so (§8.2.7).
   */
  relayed: string[];
  /** A workflow's phases and agents. Only a workflow has them. */
  workflow?: WorkflowProgress;
}

/**
 * The brief of the agent a question came from, as its row knows it.
 *
 * By the call that SENT it, falling back to the row's own id, which is the one
 * key every part of this app looks a subagent up by.
 */
function briefOf(agents: SubagentRow[], sentBy: string | null): string | null {
  if (sentBy === null) return null;
  return agents.find((a) => (a.toolCallId ?? a.id) === sentBy)?.what || null;
}

/**
 * A subagent stops working the moment it asks, and starts again when it is answered.
 *
 * The panel's row is the only place the user sees the subagent at all, and while
 * a question of its own was standing the row went on saying "working" — a
 * spinner beside work that had already stopped, waiting for the very person
 * reading the spinner. `waiting` has been in the state list since the panel was
 * written; nothing ever set it (bw-t26l.20).
 *
 * All three ways a subagent can stop are the same stop, and are drawn the
 * same way: a permission, a form it was told to fill in, a plan it put up for
 * approval. Each names the call that started the subagent, and each holds the
 * subagent until somebody answers. Marking only the permission would have left
 * the other two spinning.
 *
 * Only a running row is turned, and only a waiting row is turned back: a parked
 * or finished row is not made to work again by an answer.
 */
function nowWaiting(agents: SubagentRow[], sentBy: string | null, waiting: boolean): SubagentRow[] {
  if (sentBy === null) return agents;
  const from: AgentState = waiting ? 'running' : 'waiting';
  const to: AgentState = waiting ? 'waiting' : 'running';
  return agents.map((a) => ((a.toolCallId ?? a.id) === sentBy && a.state === from ? { ...a, state: to } : a));
}

/** The same turn, on the rows a replay builds in place. */
function waited(agents: SubagentRow[], sentBy: string | null, waiting: boolean): void {
  if (sentBy === null) return;
  const from: AgentState = waiting ? 'running' : 'waiting';
  for (const row of agents) {
    if ((row.toolCallId ?? row.id) === sentBy && row.state === from) row.state = waiting ? 'waiting' : 'running';
  }
}

/**
 * A chat with nothing driving it has nothing in flight.
 *
 * A row goes quiet when the SDK says so, and for work started in the
 * background the SDK is the only thing that ever says so — so a chat that
 * ends while a command is out leaves that row saying "working" with no
 * process, no driver and nothing left that could ever contradict it. Measured
 * on the user's own board, 2026-09-04: 57 of the 75 rows still claiming to
 * work belonged to chats that were closed, the oldest by fifteen hours.
 *
 * Closed is the only state this reads. `idle` is a turn that ended, and a
 * command sent to the background is meant to outlive its turn; ending those
 * would be the same lie told the other way. Closed means the driver has exited,
 * and the shells a driver started go with it (bw-t26l.20).
 *
 * Said as `stopped`, never as `done`: nobody watched these finish, and a row
 * that claims success it did not see is worse than one that admits it lost
 * sight of the work. The reason rides on the row so the user is not left
 * guessing why it settled.
 */
const LOST_SIGHT = 'The chat was suspended before this finished. Result unknown.';

function nothingIsDriving(agents: SubagentRow[], state: SessionState): SubagentRow[] {
  if (state !== 'dormant' || !agents.some((a) => !isOver(a.state))) return agents;
  return agents.map((a) =>
    isOver(a.state) ? a : { ...a, state: 'stopped' as AgentState, result: a.result ?? LOST_SIGHT },
  );
}

export interface SessionView {
  provider: Provider | null;
  items: TranscriptItem[];
  state: SessionState;
  stateLabel: string;
  /**
   * What the chat is doing, in the words of its own call — the command in
   * flight. Null when its standing carries nothing beyond itself (bw-xfb4).
   */
  stateDetail: string | null;
  /**
   * The call in flight, for the screen to say in its own words — the same
   * sentence the call's own card draws (bw-gci9).
   */
  stateCall: RanCall | null;
  /** When the current active step began, ms since epoch, or null when not counting. */
  stateSince: number | null;
  /** When the current busy turn began, ms since epoch, or null when not in a turn. */
  turnSince: number | null;
  cost: Cost | null;
  /**
   * How full the conversation is, as the model last reported it, against the
   * window it has. Null until it has answered once (bw-4wcd.4).
   */
  context: { used: number; window: number } | null;
  todos: TodoItem[];
  /** Every subagent and background task this chat started, oldest first (docs/agent-workbench.md §8.2.7). */
  agents: SubagentRow[];
  /** Finished rows omitted from the opening snapshot; fetched only on expansion. */
  finishedAgentCount?: number;
  /**
   * What the user wrote while the agent worked and chose to hold, oldest
   * first. Kept by the server, so it is the same list in every window and
   * after a reload (bw-r54j.1).
   */
  queued: QueuedMessage[];
  /** What the session is actually pinned to, as the agent reported it. */
  permissionMode: string | null;
  /**
   * Whether the app approves this chat's tool requests itself. Separate from
   * the permission mode, so it can be on in plan mode (bw-q8ehk.1).
   */
  autoApprove: boolean;
  /** Where this chat's workers run; set, the chat is an orchestrator. */
  workers?: WorkersChoice | null;
  model: string | null;
  effort?: string | null;
  collaborationMode: string | null;
  /** The account this chat runs on, or null for the one the computer is signed in with. */
  profile: string | null;
  /** What the message input can offer for this session: its commands, skills, models. */
  menu: SessionMenu;
  /** Thinking done in this turn when the thinking itself is withheld, as the provider estimates it. */
  thinkingTokens: number;
  error: string | null;
  lastSeq: number;
  /** Seq immediately before the oldest loaded transcript window. */
  historyCursor: number | null;
  hasOlder: boolean;
}

export interface SessionMenu {
  sharedLibrary?: { revision: string; items: { id: string; name: string; kind: string; source: string; state: string; automatic?: boolean }[] };
  commands: CommandInfo[];
  skills: string[];
  models: ModelChoice[];
  efforts: EffortChoice[];
  permissionModes: string[];
  collaborationModes: CollaborationModeChoice[];
  agentDefinitions: AgentDefinition[];
  configOptions: SessionConfigOption[];
  /** Which steering controls this session's provider has for its subagents. */
  agentControls: AgentControl[];
  /** The API endpoints this session's agent reports being pointed at. */
  providers: ApiProvider[];
  /**
   * A chat that is not awake whose provider is still being asked what `/`
   * commands it has: the menu says so rather than looking like it has none
   * (bw-zldt.2).
   */
  commandsPending?: boolean;
}

const NO_MENU: SessionMenu = { commands: [], skills: [], models: [], efforts: [], permissionModes: [], collaborationModes: [], agentDefinitions: [], agentControls: [], configOptions: [], providers: [] };

/** A chat with nothing drawn yet. Exported so the fold can be checked on its own. */
export const EMPTY: SessionView = {
  provider: null,
  items: [],
  state: 'starting',
  stateLabel: 'Starting',
  stateDetail: null,
  stateCall: null,
  stateSince: null,
  turnSince: null,
  cost: null,
  context: null,
  todos: [],
  agents: [],
  queued: [],
  permissionMode: null,
  autoApprove: false,
  model: null,
  effort: null,
  collaborationMode: null,
  profile: null,
  menu: NO_MENU,
  thinkingTokens: 0,
  error: null,
  lastSeq: 0,
  historyCursor: null,
  hasOlder: false,
};

/** A list off the wire, or the blank one when the sender never sent it. */
function list<T>(sent: T[] | undefined, blank: T[]): T[] {
  return Array.isArray(sent) ? sent : blank;
}

/**
 * The arguments a call was made with, as an object whatever the wire said.
 *
 * Same guard as the menu below, for the same reason: a chat is read back out
 * of a record written by whatever was running at the time. ACP announces a
 * call before it knows what the call was given, and the record on this machine
 * already holds hundreds of started calls whose `input` is null. Every reader
 * of a row — the language of it, the cards it puts forward, the sentence it is
 * titled with — takes a key off this without asking, so one such row took the
 * whole transcript down on the way in (bw-t26l.20).
 */
function isArguments(sent: unknown): sent is Record<string, unknown> {
  return typeof sent === 'object' && sent !== null && !Array.isArray(sent);
}

function argumentsOf(sent: Record<string, unknown> | null | undefined): Record<string, unknown> {
  return isArguments(sent) ? sent : {};
}

/**
 * A menu off the wire, every list of it guarded — including the one that
 * arrives from a running sidecar as nothing at all.
 *
 * Same reason the whole conversation is guarded (asView below): the sidecar
 * goes on running the code it was started with, so it announces the menu it
 * knew about when it started. A sidecar older than the controls has no
 * `agentControls` to send, and a panel that asks that absent list whether it
 * contains `stop` takes the chat down with it. Guarding four of the five and
 * not the newest one guards exactly the fields that were never going to be
 * missing (bw-7ks.22.31).
 */
function menuOf(sent: Partial<SessionMenu>): SessionMenu {
  return {
    ...(sent.sharedLibrary ? { sharedLibrary: sent.sharedLibrary } : {}),
    commands: list(sent.commands, NO_MENU.commands),
    skills: list(sent.skills, NO_MENU.skills),
    models: list(sent.models, NO_MENU.models),
    efforts: list(sent.efforts, NO_MENU.efforts),
    permissionModes: list(sent.permissionModes, NO_MENU.permissionModes),
    collaborationModes: list(sent.collaborationModes, NO_MENU.collaborationModes),
    agentDefinitions: list(sent.agentDefinitions, NO_MENU.agentDefinitions),
    agentControls: list(sent.agentControls, NO_MENU.agentControls),
    configOptions: list(sent.configOptions, NO_MENU.configOptions),
    providers: list(sent.providers, NO_MENU.providers),
    ...(sent.commandsPending === true ? { commandsPending: true } : {}),
  };
}

/**
 * A conversation off the wire, filled against a blank one.
 *
 * The sidecar is a process and the screen is a page: it goes on running the
 * code it was started with while the browser reloads into newer code, so a
 * screen reading a list the sidecar has never heard of reads nothing at all and
 * the whole chat goes white. That is not a hypothetical — it is what an agent
 * panel does against a sidecar started before the panel existed, and it is what
 * every reader with the program already running will meet on the next upgrade.
 *
 * Anything the sender left out is what a chat with nothing in it has, which is
 * exactly what the screen drew before that field existed.
 */
export function asView(sent: Partial<SessionView> | null | undefined): SessionView {
  const raw = sent ?? {};
  const menu = (raw.menu ?? {}) as Partial<SessionMenu>;
  return {
    ...EMPTY,
    ...raw,
    items: list(raw.items, EMPTY.items).map((item) =>
      item.kind === 'tool' && !isArguments(item.input) ? { ...item, input: argumentsOf(item.input) } : item,
    ),
    todos: list(raw.todos, EMPTY.todos),
    // Read on the way in as well as on every state event, because a snapshot
    // arrives already folded: a chat restored closed with rows still saying
    // "working" would never see another `session.state` to correct them.
    agents: nothingIsDriving(list(raw.agents, EMPTY.agents), raw.state ?? EMPTY.state),
    queued: list(raw.queued, EMPTY.queued),
    menu: menuOf(menu),
  };
}

function switchedAccount(view: SessionView, event: Extract<WbpEvent, { type: 'session.started' }>): boolean {
  return view.provider !== null && (
    view.provider !== event.provider || (view.profile ?? SYSTEM_PROFILE) !== (event.profile ?? SYSTEM_PROFILE)
  );
}

// A server that sends explicit resolutions has already closed these requests.
// Older streams can announce the new account with just session.started.
function closeSignInRequests(items: TranscriptItem[]): TranscriptProviderMessage[] {
  const current = currentProviderMessages(items);
  const closed: TranscriptProviderMessage[] = [];
  for (const item of items) {
    if (item.kind !== 'provider_message' || item.signal.kind !== 'authentication' || !current.has(item.id)) continue;
    const { id, kind, scope } = item.signal;
    closed.push({
      kind: 'provider_message', id: `resolved-${item.id}`,
      signal: { id, kind, scope, phase: 'resolved', severity: 'info' },
    });
  }
  return closed;
}

function parseMs(value: string | null | undefined): number | null {
  if (!value) return null;
  const ms = Date.parse(value);
  return Number.isFinite(ms) && ms > 0 ? ms : null;
}

const STEP_COUNTING = new Set<SessionState>([
  'starting',
  'thinking',
  'streaming',
  'running_tool',
  'waiting_for_agents',
  'waiting_permission',
  'compacting',
]);

const TURN_COUNTING = new Set<SessionState>([
  'thinking',
  'streaming',
  'running_tool',
  'waiting_for_agents',
  'waiting_permission',
  'compacting',
]);

function nextStateTimestamps(
  prev: { state: SessionState; stateLabel: string; stateDetail: string | null; stateSince: number | null; turnSince: number | null },
  e: Extract<WbpEvent, { type: 'session.state' }>,
): { stateSince: number | null; turnSince: number | null } {
  const atMs = parseMs(e.at);
  const nextLabel = e.label ?? '';
  const nextDetail = e.detail ?? null;
  let stateSince: number | null;
  if (!STEP_COUNTING.has(e.state)) {
    stateSince = null;
  } else {
    const explicit = parseMs(e.since);
    if (explicit !== null) {
      stateSince = explicit;
    } else if (
      prev.state === e.state &&
      prev.stateLabel === nextLabel &&
      (prev.stateDetail ?? '') === (nextDetail ?? '') &&
      prev.stateSince !== null
    ) {
      stateSince = prev.stateSince;
    } else {
      stateSince = atMs;
    }
  }
  let turnSince: number | null;
  if (!TURN_COUNTING.has(e.state)) {
    turnSince = null;
  } else {
    const explicit = parseMs(e.turnSince);
    turnSince = explicit ?? prev.turnSince ?? atMs;
  }
  return { stateSince, turnSince };
}

function eventAt(e: { at?: string }): { at: number } | Record<string, never> {
  const ms = e.at ? Date.parse(e.at) : NaN;
  return Number.isFinite(ms) && ms > 0 ? { at: ms } : {};
}

const noteOf = (e: Extract<WbpEvent, { type: 'note' }>): TranscriptNote => ({
  kind: 'note',
  id: e.noteId,
  rank: e.rank,
  noteKind: e.kind,
  text: e.text,
  body: e.body,
  family: e.family,
  audience: e.audience,
  ...(e.label ? { label: e.label } : {}),
  ...eventAt(e),
});

type IndexedKind = 'message' | 'thinking' | 'tool' | 'ask' | 'question' | 'plan';
type IndexedItem<K extends IndexedKind> = Extract<TranscriptItem, { kind: K }>;

interface FoldTarget {
  readonly view: SessionView;
  pushItem(item: TranscriptItem): void;
  hasItem(kind: IndexedKind, id: string): boolean;
  getItem<K extends IndexedKind>(kind: K, id: string): IndexedItem<K> | undefined;
  mutateItem<K extends IndexedKind>(
    kind: K,
    id: string,
    mutate: (item: IndexedItem<K>) => void,
  ): void;
  replaceItem<K extends IndexedKind>(
    kind: K,
    id: string,
    replace: (item: IndexedItem<K>) => IndexedItem<K>,
  ): void;
  removeItem(kind: IndexedKind, id: string): void;
  supersedeProposedPlans(): void;
  closePendingSignIns(): void;
  getAgent(id: string): SubagentRow | undefined;
  pushAgent(agent: SubagentRow): void;
  mutateAgent(id: string, mutate: (agent: SubagentRow) => void): void;
  setAgentWaiting(sentBy: string | null, waiting: boolean): void;
  stopDrivingAgents(state: SessionState): void;
  resetTranscript(): void;
}

/** A notice as its own row, named by where it happened, like `notice-<seq>`. */
function providerMessageRow(e: { seq: number; at?: string; signal: ProviderMessageSignal }): TranscriptItem {
  return { kind: 'provider_message', id: `provider-message-${e.seq}`, signal: e.signal, ...eventAt(e) };
}

/**
 * The change the wire worked out, lifted off an event that may not carry one.
 *
 * An event stored before the server began compacting diffs has none of these
 * fields, and a row built from it must come out the shape it always was rather
 * than one carrying a pile of undefineds (bw-vl3q.2).
 */
function changeFields(e: Partial<EditChange>): Partial<EditChange> {
  return {
    ...(e.hunks ? { hunks: e.hunks } : {}),
    ...(e.added === undefined ? {} : { added: e.added }),
    ...(e.removed === undefined ? {} : { removed: e.removed }),
    ...(e.beforeLines === undefined ? {} : { beforeLines: e.beforeLines }),
    ...(e.afterLines === undefined ? {} : { afterLines: e.afterLines }),
    ...(e.omittedHunks === undefined ? {} : { omittedHunks: e.omittedHunks }),
    ...(e.omittedLines === undefined ? {} : { omittedLines: e.omittedLines }),
  };
}

function applyEvent(target: FoldTarget, e: WbpEvent): void {
  const { view } = target;
  if (e.seq > view.lastSeq) view.lastSeq = e.seq;

  switch (e.type) {
    case 'session.started':
      if (switchedAccount(view, e)) target.closePendingSignIns();
      // A menu is one provider's; a chat moved to another waits for that one's.
      if (view.provider !== null && e.provider !== view.provider) view.menu = NO_MENU;
      view.provider = e.provider;
      view.permissionMode = e.permissionMode || null;
      view.autoApprove = e.autoApprove === true;
      view.collaborationMode = e.collaborationMode ?? null;
      view.model = e.model;
      view.effort = e.effort ?? null;
      view.profile = e.profile ?? null;
      break;

    case 'session.state': {
      const times = nextStateTimestamps(view, e);
      view.state = e.state;
      view.stateLabel = e.label ?? '';
      view.stateDetail = e.detail ?? null;
      view.stateCall = e.call ?? null;
      view.stateSince = times.stateSince;
      view.turnSince = times.turnSince;
      if (e.state !== 'errored') view.error = null;
      // A turn that is over owes no thinking count to the next one.
      if (e.state === 'idle' || e.state === 'errored' || e.state === 'stopped') view.thinkingTokens = 0;
      target.stopDrivingAgents(e.state);
      break;
    }

    case 'prompt.queued':
      // The same message can arrive twice, from the live stream and from a
      // snapshot taken after it; the queue lists each message once. The later
      // event replaces the earlier one in place, so a message that was sent
      // now and then stopped shows as queued again.
      // A message sent now goes to the front of the queue: the turn is being
      // ended for it, so it is the next message the chat reads.
      if (e.first) {
        view.queued = [e.message, ...view.queued.filter((queued) => queued.id !== e.message.id)];
      } else {
        view.queued = view.queued.some((queued) => queued.id === e.message.id)
          ? view.queued.map((queued) => (queued.id === e.message.id ? e.message : queued))
          : [...view.queued, e.message];
      }
      break;

    case 'prompt.released':
      view.queued = view.queued.filter((queued) => queued.id !== e.queuedId);
      break;

    case 'message.started':
      // One id is one message. A line sent again after a refused send starts
      // over in its own row rather than drawing a second copy of itself.
      target.removeItem('message', e.messageId);
      target.pushItem({
        kind: 'message',
        id: e.messageId,
        role: e.role,
        text: '',
        images: [],
        comparisons: [],
        widgets: [],
        done: false,
        parentId: e.parentToolCallId ?? null,
        ...(e.composedHere ? { composedHere: true } : {}),
        ...(e.from ? { from: e.from } : {}),
        ...(e.execution ? { execution: e.execution } : {}),
        ...eventAt(e),
      });
      break;

    case 'image':
      if (e.toolCallId) {
        target.mutateItem('tool', e.toolCallId, (it) => { it.images = [...(it.images ?? []), e.image]; });
      } else if (e.messageId !== null) {
        target.mutateItem('message', e.messageId, (it) => { it.images = [...it.images, e.image]; });
      }
      break;

    case 'image.compare':
      target.mutateItem('message', e.messageId, (it) => {
        it.comparisons = [...(it.comparisons ?? []), e.comparison];
      });
      break;

    case 'widget':
      target.mutateItem('message', e.messageId, (it) => {
        it.widgets = [...(it.widgets ?? []), e.widget];
      });
      break;

    case 'text.delta':
      target.mutateItem('message', e.messageId, (it) => { it.text += e.text; });
      break;

    case 'thinking.delta':
      // One block per thinking id, grown by its deltas — the same fold as text,
      // so replay and the live tail cannot disagree (§4).
      if (target.hasItem('thinking', e.messageId)) {
        target.mutateItem('thinking', e.messageId, (it) => { it.text += e.text; });
      } else {
        target.pushItem({
          kind: 'thinking',
          id: e.messageId,
          text: e.text,
          done: false,
          parentId: e.parentToolCallId ?? null,
          ...(e.execution ? { execution: e.execution } : {}),
          ...eventAt(e),
        });
      }
      break;

    case 'message.completed':
      target.mutateItem('message', e.messageId, (it) => {
        it.done = true;
        if (e.machine) it.machine = e.machine;
      });
      target.mutateItem('thinking', e.messageId, (it) => { it.done = true; });
      break;

    case 'message.retracted':
      target.removeItem('message', e.messageId);
      target.removeItem('thinking', e.messageId);
      break;

    case 'tool.started': {
      const row: TranscriptTool = {
        kind: 'tool',
        id: e.toolCallId,
        name: e.name,
        title: e.title,
        status: 'running',
        seconds: 0,
        startedAt: Date.parse(e.at) || 0,
        endedAt: 0,
        ...eventAt(e),
        summary: null,
        parentId: e.parentToolCallId,
        ...(e.execution ? { execution: e.execution } : {}),
        diff: null,
        input: argumentsOf(e.input),
        output: null,
        ...(e.acpKind ? { acpKind: e.acpKind } : {}),
        ...(e.mcp ? { mcp: e.mcp } : {}),
        ...(e.carries ? { carries: e.carries } : {}),
        ...(e.locations ? { locations: e.locations } : {}),
        ...(e.addressee ? { addressee: e.addressee } : {}),
      };
      // One call is one row, wherever the word about it came from. A chat
      // somebody else is working in now draws a command while it runs and
      // settles it in place when the answer lands, and a reader who looks away
      // and back is told about that same running command again — which has to
      // refresh the row already standing rather than add a second one below it
      // (bw-jaoz.5).
      // A re-announcement REFRESHES the row; it does not empty it. What the
      // call answered with arrives on its own events -- a diff, an image --
      // and rebuilding the row from the announcement alone threw those away
      // the moment the agent said one more thing about the call (bw-t26l.20).
      if (target.hasItem('tool', e.toolCallId)) {
        target.replaceItem('tool', e.toolCallId, (it) => ({
          ...row,
          diff: it.diff ?? row.diff,
          ...(it.images ? { images: it.images } : {}),
          ...(it.media ? { media: it.media } : {}),
          // A later word about the call is not a new start
          // (projection.rs agrees).
          startedAt: it.startedAt || row.startedAt,
          endedAt: it.endedAt ?? 0,
          ...(it.at || row.at ? { at: it.at || row.at } : {}),
        }));
      } else {
        target.pushItem(row);
      }
      break;
    }

    case 'tool.completed':
      // The output is KEPT. It always crossed the wire and was thrown away
      // here, which is why a command could never be opened (bw-1u1).
      target.mutateItem('tool', e.toolCallId, (it) => {
        it.status = e.ok ? 'ok' : 'failed';
        it.output = e.output;
        it.endedAt = Date.parse(e.at) || 0;
        if (e.title) it.title = e.title;
        if (e.ok && e.media?.length) it.media = e.media;
        if (e.presented?.length) it.presented = e.presented;
        // The last reading wins, and a ping that carried none leaves the
        // one already on the row: a terminal that has closed is still
        // the terminal that ran, and blanking it would take the output
        // off the screen at the moment the user goes to read it.
        if (e.terminal) it.terminal = e.terminal;
      });
      break;

    case 'note':
      target.pushItem(noteOf(e));
      break;

    case 'tool.progress':
      // A summary that did not come with this one leaves the last one standing:
      // the line says what the subagent is doing, and it is still doing it.
      target.mutateItem('tool', e.toolCallId, (it) => {
        it.seconds = Math.max(it.seconds, e.seconds);
        if (e.summary) it.summary = e.summary;
        if (e.terminal) it.terminal = e.terminal;
      });
      break;

    case 'agent.started':
      // Named work: an SDK that says the same thing twice — the level list and
      // the edge, which the SDK's own note says may arrive in either order —
      // must not draw two rows for one subagent (bw-7ks.22.3).
      if (target.getAgent(e.agentId)) {
        target.mutateAgent(e.agentId, (a) => {
          a.toolCallId = a.toolCallId ?? e.toolCallId;
          a.what = a.what || e.what;
          a.model = a.model ?? e.model;
          a.effort = a.effort ?? e.effort ?? null;
        });
      } else {
        target.pushAgent({
          id: e.agentId,
          toolCallId: e.toolCallId,
          kind: e.kind,
          what: e.what,
          agentType: e.agentType,
          model: e.model,
          effort: e.effort ?? null,
          state: 'running',
          startedAt: Date.parse(e.at) || 0,
          seconds: 0,
          tokens: 0,
          calls: 0,
          doing: null,
          result: null,
          relayed: [],
          ...(e.execution ? { execution: e.execution } : {}),
        });
      }
      break;

    case 'agent.progress':
      target.mutateAgent(e.agentId, (a) => {
        if (e.workflow) a.workflow = e.workflow;
        if (isOver(a.state)) {
          // A row that is over says what it ended with. A native provider may
          // report final usage after its terminal edge. Take only monotonic
          // totals and model identity: a stale running ping can neither lower
          // the figures nor reopen the row.
          if (e.finalUsage) {
            a.seconds = Math.max(a.seconds, e.seconds);
            a.tokens = Math.max(a.tokens, e.tokens);
            a.calls = Math.max(a.calls, e.calls);
          }
          a.model = a.model || e.model || null;
          a.effort = a.effort || e.effort || null;
          return;
        }
        a.seconds = Math.max(a.seconds, e.seconds);
        a.tokens = Math.max(a.tokens, e.tokens);
        a.calls = Math.max(a.calls, e.calls);
        // Absent means "still whatever it last said", the same bargain
        // tool.progress makes: a blank line would erase it.
        if (e.doing) a.doing = e.doing;
        if (e.model) a.model = e.model;
        if (e.effort) a.effort = e.effort;
        if (e.state) a.state = e.state;
      });
      break;

    case 'agent.relayed':
      target.mutateAgent(e.agentId, (a) => { a.relayed = [...a.relayed, e.text]; });
      break;

    case 'agent.identified':
      target.mutateAgent(e.agentId, (a) => {
        if (e.agentType) a.agentType = e.agentType;
        if (e.model) a.model = e.model;
        if (e.effort) a.effort = e.effort;
      });
      break;

    case 'agent.resumed': {
      // A finished subagent restarted. Over is over for every other edge; only
      // this one runs the row again.
      const resumed = target.getAgent(e.agentId);
      if (!resumed) break;
      const actor = resumed.agentType || resumed.execution?.actorName || `subagent ${e.agentId.slice(0, 8)}`;
      if (resumed.toolCallId) {
        target.mutateItem('tool', resumed.toolCallId, (item) => {
          item.title = `${actor} resumed`;
          item.status = 'running';
        });
      }
      target.mutateAgent(e.agentId, (a) => {
        a.state = 'running';
        a.result = null;
        a.doing = null;
      });
      break;
    }

    case 'agent.finished': {
      const finished = target.getAgent(e.agentId);
      if (!finished) break;
      const operationId = finished.toolCallId;
      const actor = finished.agentType || finished.execution?.actorName || `subagent ${e.agentId.slice(0, 8)}`;
      if (operationId) {
        target.mutateItem('tool', operationId, (item) => {
          item.title = e.state === 'done' ? `${actor} finished`
            : e.state === 'failed' ? `${actor} failed` : `${actor} stopped`;
          item.status = e.state === 'done' ? 'ok' : 'failed';
        });
      }
      target.mutateAgent(e.agentId, (a) => {
        // They stopped it, and that stays said. The SDK ends a row twice
        // over — its own notification about the work, and the receipt of
        // the call that dispatched it — and an interrupted call's receipt
        // can land after the notification saying it was stopped. Taking
        // the later one would quietly rewrite what they did into a clean
        // finish, with nothing on the screen to say otherwise
        // (bw-7ks.22.27).
        const stopped = a.state === 'stopped';
        a.state = stopped ? 'stopped' : e.state;
        if (!stopped) a.result = e.result;
        // The SDK's own numbers where it sent them, and what the row
        // already had where it did not: a finished row that blanks its
        // spend is worse than one carrying the last figure it was given.
        a.seconds = e.seconds || a.seconds;
        a.tokens = e.tokens || a.tokens;
        a.calls = e.calls || a.calls;
        a.model = e.model ?? a.model;
        a.effort = e.effort ?? a.effort;
        if (e.workflow) a.workflow = e.workflow;
      });
      break;
    }

    case 'diff':
      target.mutateItem('tool', e.toolCallId, (it) => {
        it.diff = { path: e.path, before: e.before, after: e.after, ...(e.line ? { line: e.line } : {}), ...changeFields(e) };
      });
      break;

    case 'todo':
      view.todos = e.items;
      break;

    // Left by the retired board in older transcripts; nothing reads it now.
    case 'link.bead':
      break;

    case 'ask.permission':
      target.pushItem({
        kind: 'ask',
        id: e.askId,
        toolName: e.toolName,
        ...(e.mcp ? { mcp: e.mcp } : {}),
        title: e.title,
        options: e.options,
        question: e.question,
        allowText: e.allowText,
        secret: e.secret,
        href: e.href,
        reason: e.reason,
        chosen: null,
        parentId: e.parentToolCallId ?? null,
        ...(e.execution ? { execution: e.execution } : {}),
        askedBy: briefOf(view.agents, e.parentToolCallId ?? null),
        ...eventAt(e),
      });
      target.setAgentWaiting(e.parentToolCallId ?? null, true);
      break;

    case 'ask.resolved': {
      const asked = target.getItem('ask', e.askId);
      target.mutateItem('ask', e.askId, (it) => {
        it.chosen = e.chosen;
        it.chosenBy = e.by;
      });
      target.setAgentWaiting(asked?.parentId ?? null, false);
      break;
    }

    case 'question.requested':
      target.pushItem({
        kind: 'question',
        id: e.requestId,
        blocking: e.blocking,
        questions: e.questions,
        answers: null,
        parentId: e.parentToolCallId ?? null,
        askedBy: briefOf(view.agents, e.parentToolCallId ?? null),
        ...(e.execution ? { execution: e.execution } : {}),
        ...eventAt(e),
      });
      target.setAgentWaiting(e.parentToolCallId ?? null, true);
      break;

    case 'question.resolved': {
      const asked = target.getItem('question', e.requestId);
      target.mutateItem('question', e.requestId, (it) => {
        it.answers = e.answers ?? null;
        if (!e.answers) it.unanswered = true;
      });
      target.setAgentWaiting(asked?.parentId ?? null, false);
      break;
    }

    case 'plan.proposed':
      if (target.hasItem('plan', e.proposalId)) {
        target.mutateItem('plan', e.proposalId, (it) => {
          it.markdown = e.markdown;
          it.actions = e.actions;
        });
      } else {
        target.supersedeProposedPlans();
        target.pushItem({
          kind: 'plan',
          id: e.proposalId,
          markdown: e.markdown,
          actions: e.actions,
          status: 'proposed',
          actionId: null,
          feedback: null,
          parentId: e.parentToolCallId ?? null,
          askedBy: briefOf(view.agents, e.parentToolCallId ?? null),
          ...(e.execution ? { execution: e.execution } : {}),
          ...eventAt(e),
        });
      }
      target.setAgentWaiting(e.parentToolCallId ?? null, true);
      break;

    case 'plan.resolved': {
      const asked = target.getItem('plan', e.proposalId);
      target.mutateItem('plan', e.proposalId, (it) => {
        it.status = e.status;
        it.actionId = e.actionId;
        it.feedback = e.feedback ?? null;
      });
      target.setAgentWaiting(asked?.parentId ?? null, false);
      break;
    }

    case 'thinking.progress':
      view.thinkingTokens = e.tokens;
      break;

    case 'session.menu':
      view.menu = menuOf(e);
      break;

    case 'session.pinned':
      // A null field says nothing about that setting; what was there stays.
      // The tool changing the mode by itself reports only the mode, and it must
      // not blank the model on its way past (bw-1u1.43).
      if (e.permissionMode !== null) view.permissionMode = e.permissionMode;
      if (typeof e.autoApprove === 'boolean') view.autoApprove = e.autoApprove;
      if (e.workers !== undefined) view.workers = e.workers;
      if (e.model !== null) view.model = e.model;
      if (e.effort != null) view.effort = e.effort;
      if (e.collaborationMode != null) view.collaborationMode = e.collaborationMode;
      if (e.configOptions?.length) {
        const selected = new Map(e.configOptions.map((option) => [option.id, option.currentValue]));
        view.menu = {
          ...view.menu,
          configOptions: view.menu.configOptions.map((option) =>
            selected.has(option.id) ? { ...option, currentValue: selected.get(option.id)! } : option,
          ),
        };
      }
      break;

    case 'cost':
      view.cost = e.cost;
      break;

    case 'context':
      view.context = { used: e.used, window: e.window };
      break;

    case 'error':
      view.error = e.message;
      break;

    case 'provider.message':
      // Every notice is a line of the transcript, kept where it happened like
      // any other line. A later notice with the same id, cleared or not, does
      // not remove it; it only means this one is no longer the current one
      // (`currentProviderMessages`). Nothing here ever removes a row, so a
      // reload, a reconnect and a page read back all draw the same lines.
      view.error = null;
      target.pushItem(providerMessageRow(e));
      break;

    case 'notice':
      target.pushItem({
        kind: 'notice',
        id: `notice-${e.seq}`,
        text: e.text,
        family: e.family,
        audience: e.audience,
        ...eventAt(e),
      });
      break;

    // What follows replaces what came before: a chat re-read under a newer
    // reading of the record republishes its whole transcript, and a browser
    // already drawing the old copy must drop it rather than append (bw-1u1.27).
    case 'transcript.reset':
      target.resetTranscript();
      break;

    default:
      break;
  }
}

class ImmutableTarget implements FoldTarget {
  readonly view: SessionView;
  private itemsOwned = false;
  private agentsOwned = false;

  constructor(input: SessionView) {
    this.view = { ...input };
  }

  private ownItems(): TranscriptItem[] {
    if (!this.itemsOwned) {
      this.view.items = [...this.view.items];
      this.itemsOwned = true;
    }
    return this.view.items;
  }

  private ownAgents(): SubagentRow[] {
    if (!this.agentsOwned) {
      this.view.agents = [...this.view.agents];
      this.agentsOwned = true;
    }
    return this.view.agents;
  }

  pushItem(item: TranscriptItem): void {
    this.ownItems().push(item);
  }

  hasItem(kind: IndexedKind, id: string): boolean {
    return this.view.items.some((it) => it.kind === kind && it.id === id);
  }

  getItem<K extends IndexedKind>(kind: K, id: string): IndexedItem<K> | undefined {
    return this.view.items.find((it) => it.kind === kind && it.id === id) as IndexedItem<K> | undefined;
  }

  mutateItem<K extends IndexedKind>(
    kind: K,
    id: string,
    mutate: (item: IndexedItem<K>) => void,
  ): void {
    const items = this.view.items;
    for (let i = 0; i < items.length; i += 1) {
      const it = items[i]!;
      if (it.kind === kind && it.id === id) {
        const clone = { ...it } as IndexedItem<K>;
        mutate(clone);
        this.ownItems()[i] = clone;
      }
    }
  }

  replaceItem<K extends IndexedKind>(
    kind: K,
    id: string,
    replace: (item: IndexedItem<K>) => IndexedItem<K>,
  ): void {
    const items = this.view.items;
    for (let i = 0; i < items.length; i += 1) {
      const it = items[i]!;
      if (it.kind === kind && it.id === id) {
        this.ownItems()[i] = replace(it as IndexedItem<K>);
      }
    }
  }

  removeItem(kind: IndexedKind, id: string): void {
    if (!this.hasItem(kind, id)) return;
    this.view.items = this.view.items.filter((it) => it.kind !== kind || it.id !== id);
    this.itemsOwned = true;
  }

  supersedeProposedPlans(): void {
    const items = this.view.items;
    for (let i = 0; i < items.length; i += 1) {
      const it = items[i]!;
      if (it.kind === 'plan' && it.status === 'proposed') {
        this.ownItems()[i] = { ...it, status: 'superseded' };
      }
    }
  }

  closePendingSignIns(): void {
    const closed = closeSignInRequests(this.view.items);
    if (closed.length) this.ownItems().push(...closed);
  }

  getAgent(id: string): SubagentRow | undefined {
    return this.view.agents.find((a) => a.id === id);
  }

  pushAgent(agent: SubagentRow): void {
    this.ownAgents().push(agent);
  }

  mutateAgent(id: string, mutate: (agent: SubagentRow) => void): void {
    const agents = this.view.agents;
    for (let i = 0; i < agents.length; i += 1) {
      const agent = agents[i]!;
      if (agent.id === id) {
        const clone = { ...agent };
        mutate(clone);
        this.ownAgents()[i] = clone;
      }
    }
  }

  setAgentWaiting(sentBy: string | null, waiting: boolean): void {
    const next = nowWaiting(this.view.agents, sentBy, waiting);
    if (next !== this.view.agents) {
      this.view.agents = next;
      this.agentsOwned = true;
    }
  }

  stopDrivingAgents(state: SessionState): void {
    const next = nothingIsDriving(this.view.agents, state);
    if (next !== this.view.agents) {
      this.view.agents = next;
      this.agentsOwned = true;
    }
  }

  resetTranscript(): void {
    this.view.items = [];
    this.itemsOwned = true;
    this.view.historyCursor = null;
    this.view.hasOlder = false;
    this.view.agents = [];
    this.agentsOwned = true;
    if (this.view.finishedAgentCount !== undefined) this.view.finishedAgentCount = 0;
  }
}

class BatchTarget implements FoldTarget {
  readonly view: SessionView;
  private accountStart = 0;
  // Where each item sits, by name. A message and a block of thinking can carry
  // the same name — they are the same turn of the conversation — so they are
  // looked up apart from one another.
  private readonly index: Record<IndexedKind, Map<string, number>> = {
    message: new Map(),
    thinking: new Map(),
    tool: new Map(),
    ask: new Map(),
    question: new Map(),
    plan: new Map(),
  };
  private readonly agentAt = new Map<string, number>();

  constructor() {
    this.view = { ...EMPTY, items: [], agents: [], todos: [], queued: [] };
  }

  pushItem(item: TranscriptItem): void {
    const at = this.view.items.length;
    this.view.items.push(item);
    if (item.kind in this.index) {
      this.index[item.kind as IndexedKind].set(item.id, at);
    }
  }

  hasItem(kind: IndexedKind, id: string): boolean {
    return this.index[kind].has(id);
  }

  getItem<K extends IndexedKind>(kind: K, id: string): IndexedItem<K> | undefined {
    const at = this.index[kind].get(id);
    return at === undefined ? undefined : (this.view.items[at] as IndexedItem<K>);
  }

  mutateItem<K extends IndexedKind>(
    kind: K,
    id: string,
    mutate: (item: IndexedItem<K>) => void,
  ): void {
    const at = this.index[kind].get(id);
    if (at !== undefined) {
      mutate(this.view.items[at] as IndexedItem<K>);
    }
  }

  replaceItem<K extends IndexedKind>(
    kind: K,
    id: string,
    replace: (item: IndexedItem<K>) => IndexedItem<K>,
  ): void {
    const at = this.index[kind].get(id);
    if (at !== undefined) {
      this.view.items[at] = replace(this.view.items[at] as IndexedItem<K>);
    }
  }

  removeItem(kind: IndexedKind, id: string): void {
    const map = this.index[kind];
    const at = map.get(id);
    if (at === undefined) return;
    this.view.items.splice(at, 1);
    map.delete(id);
    if (at < this.accountStart) this.accountStart -= 1;
    for (const idx of Object.values(this.index)) {
      idx.forEach((row, key) => {
        if (row > at) idx.set(key, row - 1);
      });
    }
  }

  supersedeProposedPlans(): void {
    this.index.plan.forEach((at) => {
      const item = this.view.items[at] as TranscriptPlan;
      if (item.status === 'proposed') item.status = 'superseded';
    });
  }

  closePendingSignIns(): void {
    // Visit each account's rows only once, even on a long replay.
    const closed = closeSignInRequests(this.view.items.slice(this.accountStart));
    for (const item of closed) this.pushItem(item);
    this.accountStart = this.view.items.length;
  }

  getAgent(id: string): SubagentRow | undefined {
    const at = this.agentAt.get(id);
    return at === undefined ? undefined : this.view.agents[at];
  }

  pushAgent(agent: SubagentRow): void {
    this.agentAt.set(agent.id, this.view.agents.length);
    this.view.agents.push(agent);
  }

  mutateAgent(id: string, mutate: (agent: SubagentRow) => void): void {
    const at = this.agentAt.get(id);
    if (at !== undefined) {
      mutate(this.view.agents[at]!);
    }
  }

  setAgentWaiting(sentBy: string | null, waiting: boolean): void {
    waited(this.view.agents, sentBy, waiting);
  }

  stopDrivingAgents(state: SessionState): void {
    this.view.agents = nothingIsDriving(this.view.agents, state);
  }

  resetTranscript(): void {
    this.view.items.length = 0;
    this.accountStart = 0;
    for (const idx of Object.values(this.index)) idx.clear();
    this.view.agents.length = 0;
    this.agentAt.clear();
    this.view.historyCursor = null;
    this.view.hasOlder = false;
    if (this.view.finishedAgentCount !== undefined) this.view.finishedAgentCount = 0;
  }
}

/** Applies one event to the view. Pure, so replay and live tail agree by construction. */
export function reduce(view: SessionView, e: WbpEvent): SessionView {
  const target = new ImmutableTarget(view);
  applyEvent(target, e);
  return target.view;
}

/**
 * The whole log in one pass.
 *
 * `reduce` copies on write and scans for each event, which is right for a
 * single arriving event and quadratic for a replay. Here each item is indexed
 * by name and the conversation is built in place through the same `applyEvent`
 * rules, so the price is the log's length and both paths stay identical by
 * construction.
 */
export function foldAll(events: readonly WbpEvent[]): SessionView {
  const target = new BatchTarget();
  for (const e of events) applyEvent(target, e);
  return target.view;
}
