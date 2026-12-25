/**
 * Which kinds of message a conversation draws, as a tree the user switches.
 *
 * A busy chat is mostly the agent's own working — files read, commands run,
 * quiet notes about itself — and what it actually SAID is a handful of rows
 * buried in it. The user wants to turn the working off and read the answers,
 * or turn everything but the commands off and watch what it touched. So the
 * kinds are a tree: you beside the agent at the top, the agent's replies,
 * thinking, commands, status lines, questions and reports beneath it, and under
 * commands one entry for every tool this conversation actually used (bw-qdim).
 *
 * Two rules make the tree behave the way a reader expects rather than the way a
 * set of checkboxes does:
 *
 *  - What is remembered is what they switched OFF. A switch nobody has touched is
 *    on, so a tool used here for the first time — and a kind we add to the chat
 *    next month — arrives visible instead of silently missing from a
 *    conversation they thought they were reading whole. The one exception is the
 *    machine's own side, which starts off: see `QUIET` (bw-6jq5).
 *  - Turning a group off hides everything under it and forgets what was off
 *    inside it, so turning the group back on gives them all of it back rather
 *    than whatever remained of it the last time they were in there.
 */
import { currentProviderMessages } from '@/workbench/provider-messages';
import {
  AUDIENCES,
  drawnRows,
  FAMILIES,
  machineIn,
  OFF_BY_DEFAULT,
  type Audience,
  type MachineFamily,
} from '@/workbench/system-messages';
import type { TranscriptItem } from '@/workbench/use-session';

/**
 * Where the user's choice is remembered between visits.
 *
 * The number moved when audience became the top of the status tree: every
 * switch under it is spelled differently now, so a choice written by the old
 * build names nothing and would silently read as "they turned nothing off" —
 * which is exactly the chat full of bookkeeping this job removed. A new name
 * hands them the new default once and keeps the old choice out of the way
 * (bw-6jq5).
 */
export const CHAT_FILTER = 'workbench.chat-filter.2';

/**
 * A kind's name in the tree. The fixed ones are spelled out; a tool is
 * `tool:` and its own name, which is a prefix rather than a dotted path because
 * a tool may be called anything at all — an MCP tool's name is its server's
 * name run together with its own — and a delimiter it might contain would cut
 * the tree in the wrong place.
 */
export type KindId = string;

export const YOU = 'you';
export const AGENT = 'agent';
export const REPLIES = 'replies';
export const THINKING = 'thinking';
export const COMMANDS = 'commands';
export const STATUS = 'status';
export const QUESTIONS = 'questions';

/**
 * Watchers' notes, beside you and the agent: their own group, with one
 * switch per watcher that spoke in this chat. A watcher is `watcher:` and its
 * id, a prefix for the same reason a tool is one.
 */
export const WATCHERS = 'watchers';
export const watcherKind = (id: string): KindId => `watcher:${id}`;
export const isWatcher = (id: KindId): boolean => id.startsWith('watcher:');

/** The tool's own name, as the agent reported it. */
export const toolKind = (name: string): KindId => `tool:${name}`;
export const toolName = (id: KindId): string => id.slice('tool:'.length);
export const isTool = (id: KindId): boolean => id.startsWith('tool:');

/**
 * A system message's switch: who it is for under status, its family under that,
 * and its own kind under the family.
 *
 * Audience is the top of the three because it is the one the user reaches
 * for: everything meant for them, or all of it. Family is kept beneath because
 * hook chatter and a chat that ran out of room are both status lines and are
 * not remotely the same news, so one switch over the pair of them is no switch
 * at all (bw-jkh2.14). And inside a family the user wants one kind gone
 * rather than all of them — the hook that fires on every prompt, but not the
 * hook that refused a turn (bw-jkh2.19).
 *
 * Neither an audience nor a family can contain a slash and a kind may, so the
 * first two separate the three and everything after the second is the kind.
 */
export const audienceKind = (who: Audience): KindId => `status:${who}`;
export const statusKind = (who: Audience, family: MachineFamily): KindId => `status:${who}/${family}`;
export const statusOf = (who: Audience, family: MachineFamily, kind: string): KindId =>
  `status:${who}/${family}/${kind}`;
export const isStatus = (id: KindId): boolean => id.startsWith('status:');
const cut = (id: KindId): [Audience, MachineFamily | null, string | null] => {
  const rest = id.slice('status:'.length);
  const at = rest.indexOf('/');
  if (at === -1) return [rest as Audience, null, null];
  const who = rest.slice(0, at) as Audience;
  const under = rest.slice(at + 1);
  const then = under.indexOf('/');
  return then === -1
    ? [who, under as MachineFamily, null]
    : [who, under.slice(0, then) as MachineFamily, under.slice(then + 1)];
};
export const audienceOfKind = (id: KindId): Audience => cut(id)[0];
export const familyOfKind = (id: KindId): MachineFamily | null => cut(id)[1];
export const kindUnder = (id: KindId): string | null => cut(id)[2];

/** What each fixed kind is called on screen, in the user's words. */
const LABELS: Record<string, string> = {
  [YOU]: 'You',
  [WATCHERS]: 'Watchers',
  [AGENT]: 'The agent',
  [REPLIES]: 'Replies',
  [THINKING]: 'Thinking',
  [COMMANDS]: 'Commands',
  [STATUS]: 'Status lines',
  [QUESTIONS]: 'Questions',
};

/** What each audience is called on screen. The switch the user reaches for. */
const AUDIENCE_LABELS: Record<Audience, string> = {
  you: 'For you',
  machine: 'System',
};

/** What each family is called on screen — severity and cause, in their words. */
const FAMILY_LABELS: Record<MachineFamily, string> = {
  stopped: 'Stopped',
  failed: 'Failed',
  waiting: 'Rate limits & retries',
  memory: 'Memory',
  background: 'News',
  breathing: 'Routine',
};

/**
 * What each kind of system message is called on screen.
 *
 * The driver's own names are for the wire — `system/hook_started` is not a
 * thing to offer a reader. A kind with no entry here is drawn from its own
 * name, so a kind the chat grows next month arrives with a readable switch
 * rather than none at all.
 */
const KIND_LABELS: Record<string, string> = {
  'user/synthetic': 'Interrupts',
  'user/pasted_image': 'Images you pasted',
  'user/command_output': 'Command output',
  'user/fork_brief': 'Fork briefs',
  'user/note': 'System notes',
  'system/worker_shutting_down': 'Worker shutdown',
  conversation_reset: 'Conversation reset',
  result: 'Turn results',
  'system/permission_denied': 'Denied permissions',
  'system/model_refusal_no_fallback': 'Model refusals',
  'system/model_refusal_fallback': 'Model refusals',
  'system/mirror_error': 'Mirror errors',
  'system/hook_response': 'Hook responses',
  auth_status: 'Signing in',
  'system/plugin_install': 'Plugins',
  'system/api_retry': 'Retries',
  rate_limit_event: 'Your usage limit',
  'system/compact_boundary': 'Compactions',
  'system/memory_recall': 'Memory recalled',
  'system/status': 'Status updates',
  'system/task_started': 'Subagents started',
  'system/task_notification': 'Subagent results',
  'system/informational': 'Notices',
  'system/notification': 'Notices',
  mode: 'Mode changes',
  model: 'Model changes',
  'system/hook_started': 'Hooks starting',
  'system/hook_progress': 'Hook progress',
  tool_use_summary: 'Command summaries',
  'app/notice': 'App notices',
};

/** A kind nobody has named, said as well as its own name allows. */
const saidPlainly = (kind: string): string => {
  const tail = kind.includes('/') ? kind.slice(kind.indexOf('/') + 1) : kind;
  const words = tail.replace(/[_-]+/g, ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
};

/** A message's watchers, the one that names it first, as `from` lists them. */
const watchersOf = (item: TranscriptItem): string[] => {
  if (item.kind !== 'message' || item.from?.kind !== 'watcher') return [];
  const named = item.from.watchers ?? (item.from.watcher ? [item.from.watcher] : []);
  return named.map((watcher) => watcher.id);
};

/**
 * What a watcher is called in this conversation: its notes' label without
 * the " notes" or " asks" its messages end in. One that only shared a merged
 * message goes by its id.
 */
function watcherNames(items: TranscriptItem[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const item of items) {
    if (item.kind !== 'message' || item.from?.kind !== 'watcher' || item.from.watchers) continue;
    const id = item.from.watcher?.id;
    if (!id || names.has(id)) continue;
    names.set(id, item.from.label.replace(/^Worker "[^"]*": /, '').replace(/ (notes|asks)$|: .*$/, ''));
  }
  return names;
}

export const labelOf = (id: KindId): string => {
  if (isWatcher(id)) return id.slice('watcher:'.length);
  if (isTool(id)) return toolName(id);
  if (!isStatus(id)) return LABELS[id] ?? id;
  const kind = kindUnder(id);
  if (kind !== null) return KIND_LABELS[kind] ?? saidPlainly(kind);
  const family = familyOfKind(id);
  return family === null ? AUDIENCE_LABELS[audienceOfKind(id)] : FAMILY_LABELS[family];
};

/** The kind directly above this one, or null for the two at the top. */
export function above(id: KindId): KindId | null {
  if (isTool(id)) return COMMANDS;
  if (isWatcher(id)) return WATCHERS;
  if (isStatus(id)) {
    const family = familyOfKind(id);
    if (family === null) return STATUS;
    if (kindUnder(id) === null) return audienceKind(audienceOfKind(id));
    return statusKind(audienceOfKind(id), family);
  }
  if (id === YOU || id === AGENT || id === WATCHERS) return null;
  return AGENT;
}

/** This kind and every kind above it, nearest first. */
export function upward(id: KindId): KindId[] {
  const chain: KindId[] = [id];
  for (let up = above(id); up !== null; up = above(up)) chain.push(up);
  return chain;
}

/** Which switch one row of the conversation answers to. */
export function kindOf(item: TranscriptItem): KindId {
  return transcriptKind(item);
}

function transcriptKind(item: TranscriptItem, current?: ReadonlySet<string>): KindId {
  // Asked of the drawing first: an interrupt arrives shaped like something they
  // typed and is drawn as a system message, and the switch has to follow the
  // page rather than the wire (bw-jkh2.12).
  const machine = machineIn(item, current);
  if (machine !== null) return statusOf(machine.audience, machine.family, machine.kind);
  const watcher = watchersOf(item)[0];
  if (watcher !== undefined) return watcherKind(watcher);
  switch (item.kind) {
    case 'message':
      return item.role === 'user' ? YOU : REPLIES;
    case 'thinking':
      return THINKING;
    case 'tool':
      return toolKind(item.name);
    case 'ask':
    case 'question':
    case 'plan':
      return QUESTIONS;
    // Never reached: a note and a notice both draw as system messages and were
    // answered above. Kept so the switch stays exhaustive over the kinds.
    case 'note':
    case 'notice':
    case 'provider_message':
      return STATUS;
  }
}

/** One line of the tree on screen. */
export interface KindNode {
  id: KindId;
  label: string;
  /** How many rows of THIS conversation it matches, its children included. */
  count: number;
  children: KindNode[];
}

/** How the switch reads: fully on, fully off, or on in part. */
export type SwitchState = 'on' | 'off' | 'half';

const UNDER_AGENT = [REPLIES, THINKING, COMMANDS, STATUS, QUESTIONS];

/**
 * The tree for one conversation: the fixed kinds always, and under commands
 * exactly the tools it used, in the order a reader scans a list — by name.
 */
export function treeOf(items: TranscriptItem[]): KindNode[] {
  // Counted as the page draws it, not as the record holds it: a run of eight
  // retries is one row with an 8 on it, and a count of 8 beside a switch that
  // removes one row would be a lie about what disabling it costs.
  const tally = new Map<KindId, number>();
  // Subagent work is not in the conversation at all (see `showing`),
  // so it is not in what turning a switch off would cost the user either.
  for (const row of drawnRows(items.filter((item) => !fromSubagent(item)))) {
    const id = row.row === 'machine' ? statusOf(row.audience, row.family, row.kind) : kindOf(row.item);
    tally.set(id, (tally.get(id) ?? 0) + 1);
  }

  const tools = Array.from(tally.keys())
    .filter(isTool)
    .sort((a, b) => toolName(a).localeCompare(toolName(b)))
    .map((id) => leaf(id, tally));

  // Their side first, then the machine's. Inside each, the families' own order,
  // which runs from what stopped the work down to what the machine says while
  // it breathes — not alphabetically, which would put the noise first. Inside a
  // family, by the name the user reads.
  //
  // An audience with nothing in it is still drawn: a chat where the machine
  // said nothing at all must not look like a chat whose machine side has gone
  // missing, and the group is where the user goes to check (bw-6jq5).
  const audiences = AUDIENCES.map((who) => {
    const families = FAMILIES.map((family) => {
      const kinds = Array.from(tally.keys())
        .filter(
          (id) =>
            isStatus(id) &&
            kindUnder(id) !== null &&
            audienceOfKind(id) === who &&
            familyOfKind(id) === family,
        )
        .sort((a, b) => labelOf(a).localeCompare(labelOf(b)))
        .map((id) => leaf(id, tally));
      return kinds.length === 0 ? null : group(statusKind(who, family), kinds);
    }).filter((node): node is KindNode => node !== null);
    return group(audienceKind(who), families);
  });

  const branches = UNDER_AGENT.map((id) =>
    id === COMMANDS ? group(COMMANDS, tools) : id === STATUS ? group(STATUS, audiences) : leaf(id, tally),
  );

  // Only watchers that spoke here, by name; a watcher that only shared a
  // merged message still gets its switch.
  const names = watcherNames(items);
  const spoke = new Set<string>();
  for (const item of items) for (const id of watchersOf(item)) spoke.add(id);
  const watchers = Array.from(spoke)
    .map((id) => ({ ...leaf(watcherKind(id), tally), label: names.get(id) ?? id }))
    .sort((a, b) => a.label.localeCompare(b.label));

  const top = [leaf(YOU, tally), group(AGENT, branches)];
  return watchers.length === 0 ? top : [...top, group(WATCHERS, watchers)];
}

const leaf = (id: KindId, tally: Map<KindId, number>): KindNode => ({
  id,
  label: labelOf(id),
  count: tally.get(id) ?? 0,
  children: [],
});

const group = (id: KindId, children: KindNode[]): KindNode => ({
  id,
  label: labelOf(id),
  count: children.reduce((sum, child) => sum + child.count, 0),
  children,
});

/**
 * How a switch reads. A group is off when it is switched off itself or sits
 * under one that is; otherwise it is whatever its children agree on, and half
 * when they disagree — which is what tells the user commands is filtered
 * without their having to open it.
 */
export function switchOf(node: KindNode, off: ReadonlySet<KindId>): SwitchState {
  if (upward(node.id).some((id) => off.has(id))) return 'off';
  if (node.children.length === 0) return 'on';
  const states = node.children.map((child) => switchOf(child, off));
  if (states.every((s) => s === 'on')) return 'on';
  if (states.every((s) => s === 'off')) return 'off';
  return 'half';
}

/**
 * Flip one switch. A group going off is recorded as one entry and its children
 * forgotten, so switching it back on hands the user the whole of it — and so
 * a tool that first appears while commands is off stays off with the rest of
 * them rather than arriving alone in an empty group.
 *
 * The whole tree is needed, not just the switch that was clicked: turning one
 * tool back on while commands is off has to say what happens to the OTHER
 * tools, and the answer — they stay off — cannot be written down without
 * knowing which tools this conversation has (bw-qdim.9).
 */
export function flip(off: ReadonlySet<KindId>, node: KindNode, tree: KindNode[]): Set<KindId> {
  const next = new Set(off);
  const going = switchOf(node, off) !== 'off';
  if (!going) letThrough(next, node.id, tree);
  for (const child of descend(node)) next.delete(child);
  next.delete(node.id);
  if (going) next.add(node.id);
  return next;
}

/**
 * Open a path down to one switch through the groups above it.
 *
 * A group is switched off as a single entry, which is what makes turning it
 * back on give the user all of it. The cost is that a switch inside it is
 * then off by inheritance and has nothing of its own to remove — clicking it
 * did nothing at all, which reads as a broken control. So each group on the way
 * down is opened and its own children switched off individually, leaving
 * exactly the one the user asked for standing and the group reading half-on.
 */
function letThrough(off: Set<KindId>, id: KindId, tree: KindNode[]): void {
  const path = upward(id).reverse();
  let inherited = false;
  for (let i = 0; i < path.length - 1; i += 1) {
    const parent = path[i]!;
    const onward = path[i + 1]!;
    const wasOff = inherited || off.has(parent);
    off.delete(parent);
    if (!wasOff) continue;
    for (const child of find(tree, parent)?.children ?? []) {
      if (child.id !== onward) off.add(child.id);
    }
    inherited = true;
  }
}

/** One switch in the tree, by name. */
function find(tree: KindNode[], id: KindId): KindNode | null {
  for (const node of tree) {
    if (node.id === id) return node;
    const under = find(node.children, id);
    if (under) return under;
  }
  return null;
}

const descend = (node: KindNode): KindId[] =>
  node.children.flatMap((child) => [child.id, ...descend(child)]);

/** Nothing switched off at all — every kind the conversation holds. */
export const EVERYTHING: ReadonlySet<KindId> = new Set<KindId>();

/**
 * What is off before they touch anything: the machine's own side, whole.
 *
 * The rest of the tree arrives on, so a kind the chat grows next month is never
 * silently missing from a conversation they thought they were reading whole. The
 * machine's own side is the one exception, and it is not a close call. Over
 * three days of this manager's real chats, most of what was drawn by default
 * was the machine talking to itself: which mode it is in, a usage limit window
 * that is open, a subagent started and a subagent finished. The user cannot act on any
 * of it, and it buried the few lines they could (bw-6jq5). The count itself lives
 * once, in docs/agent-workbench.md §8.2.4, beside the check that produces it.
 *
 * Off by audience rather than by family, because loudness was never the
 * question. A hook that refused THEIR turn and a hook that fired on every prompt
 * are both routine by cause and are not remotely the same news; an agent that
 * FAILED is on this side of the line while the same agent finishing quietly is
 * not. One switch — the group at the top — hands them the whole machine side
 * back when they want to know what it is doing.
 */
export const QUIET: ReadonlySet<KindId> = new Set<KindId>(OFF_BY_DEFAULT.map(audienceKind));

/**
 * Whether a row a subagent produced belongs in the main transcript.
 *
 * One thing is: a failure. A subagent going wrong is what the user must not have to
 * click to find out about — the same judgement the machine side of the filter
 * already makes, where an agent that FAILED is shown and the same agent
 * finishing quietly is not (see QUIET).
 *
 * A question is the other, and it never reaches this test: a question was never
 * one of the kinds that nest under the call that started them, precisely so that a
 * subagent stopped on a permission prompt cannot be filtered into silence.
 *
 * Everything else it did — its commands, its sentences, its thinking — is on
 * its own card in the rail and in the conversation opened from it.
 */
function worthHisTranscript(item: TranscriptItem): boolean {
  return item.kind === 'tool' && item.status === 'failed';
}

/**
 * Whether this row came from a subagent rather than from the chat itself.
 *
 * The one test behind both halves of the user's transcript: what is drawn in
 * it, and what the counts beside the switches say drawing costs. They read the
 * same rows or the count is a lie about a price (bw-qdim.12).
 */
export function fromSubagent(item: TranscriptItem): boolean {
  // Coalesced rather than tested against null alone: the SDK leaves the field
  // off a call the chat made itself, so a row of the chat's own arrives carrying
  // `undefined` where the type promises `null`, and a strict test reads every
  // one of them as a subagent's.
  const parent =
    item.kind === 'tool' || item.kind === 'message' || item.kind === 'thinking' ? (item.parentId ?? null) : null;
  return parent !== null && !worthHisTranscript(item);
}

/**
 * The rows this conversation draws.
 *
 * Subagent work is NOT in it. The transcript is the main agent's own
 * turn, and a subagent's every command, sentence and thought drawn inline buried
 * that turn: one scout reading a directory put thirty rows between the question
 * they asked and the answer they were waiting for (the manager's screenshot,
 * 2026-08-25). None of it is lost — the card in the rail says what the subagent is
 * doing this second, and the conversation opened from that card is the whole of
 * it (§8.2.7). What stays inline is what they have to act on: {@link
 * worthHisTranscript}.
 *
 * The call that started the subagent stays too, of course: it is the chat's own
 * row, not the subagent's, and hiding it would leave the work unaccounted for.
 *
 * Where a kind they switched off IS the call that sent one, everything under it
 * goes with it — hiding the call and leaving the work it spawned standing loose
 * would read as the agent doing that work itself (bw-7ks.22.2).
 */
export function showing(
  items: TranscriptItem[],
  off: ReadonlySet<KindId>,
  current: ReadonlySet<string> = currentProviderMessages(items),
): TranscriptItem[] {
  const gone = new Set<string>();
  const kept: TranscriptItem[] = [];
  for (const item of items) {
    const sentBy =
      item.kind === 'tool' || item.kind === 'message' || item.kind === 'thinking' ? item.parentId : null;
    const hidden =
      upward(transcriptKind(item, current)).some((id) => off.has(id)) ||
      (sentBy !== null && gone.has(sentBy)) ||
      fromSubagent(item);
    if (hidden) gone.add(item.id);
    else kept.push(item);
  }
  return kept;
}

/**
 * Whether the user is looking at a conversation THEY switched off.
 *
 * `NothingShowing` was written for one reader: the one who switched their last
 * kind off and cannot tell a filtered conversation from a broken one. A chat
 * that has only just opened is not them. Its first rows are the machine's own
 * start-up lines and the quiet start hides those before they have touched
 * anything, so every new chat greeted them with "all 2 rows here are switched
 * off" and a button offering to undo a default they never chose (bw-aqpc).
 *
 * So the notice answers to the switches THEY disabled, and a row hidden by
 * nothing but the quiet start raises none. Measured against `QUIET` itself
 * rather than against whether anything has been remembered: a reader who hands
 * the machine's side back and switches Replies off instead is filtering again,
 * and the entry they added is their however the rest of the set reads. The one
 * thing this cannot tell apart is the machine's side switched off by their own
 * hand, which is the same entry the app writes for them — and it is not worth
 * telling apart, because the answer either way is the one they already have.
 */
export function hisDoing(items: TranscriptItem[], off: ReadonlySet<KindId>): boolean {
  const current = currentProviderMessages(items);
  return items.some((item) => upward(transcriptKind(item, current)).some((id) => off.has(id) && !QUIET.has(id)));
}

/** The filters the user disabled last time, or the defaults if they never have. */
export function remembered(): Set<KindId> {
  if (typeof localStorage === 'undefined') return new Set(QUIET);
  const stored = localStorage.getItem(CHAT_FILTER);
  // Never been here: the machine's own side starts off, everything else on.
  if (stored === null) return new Set(QUIET);
  try {
    const parsed = JSON.parse(stored);
    return new Set(Array.isArray(parsed) ? parsed.filter((id) => typeof id === 'string') : []);
  } catch {
    // A choice we cannot read is not worth losing a conversation over.
    return new Set(QUIET);
  }
}

/** Remember it. Written where it is changed, never mirrored from an effect. */
export function remember(off: ReadonlySet<KindId>): void {
  if (typeof localStorage === 'undefined') return;
  localStorage.setItem(CHAT_FILTER, JSON.stringify(Array.from(off)));
}
