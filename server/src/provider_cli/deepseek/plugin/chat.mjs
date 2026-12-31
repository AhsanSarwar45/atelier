// One conversation: its main agent, its subagents, and the turn under way.

import { heard, spoken } from './content.mjs';
import { coded, createUserMessage, installModelSelection, ready, report, setSandboxMode, wait } from './dsh.mjs';
import { added, connect, isMcp } from './mcp.mjs';
import { changed, compactsAt, expired, options, signedIn, unreadable } from './models.mjs';
import { INTERNAL, INVALID, Refused } from './rpc.mjs';
import { placed, Thread } from './thread.mjs';
import { purpose, WIDTH } from './tools.mjs';
import { acpUsage } from './usage.mjs';

const PLAN = 'plan';
const USUAL = 'workspace-write';
/** The permission modes, with the sandbox of each. `mod.rs` names them. */
const MODES = {
  'read-only': 'read-only',
  [PLAN]: 'read-only',
  [USUAL]: 'workspace-write',
  'danger-full-access': 'danger-full-access',
};

/** Commands Atelier has its own controls for, and one that writes to DeepSeek. */
const LEFT_OUT = ['feedback', 'permission', 'plan'];

const REASONS = { completed: 'end_turn', 'max-tokens': 'max_tokens', aborted: 'cancelled', interrupted: 'cancelled' };
const HELPER_ENDED = { completed: 'completed', 'max-tokens': 'completed', aborted: 'cancelled' };

const USER = { kind: 'user' };
/** The source of the messages Atelier hands over. Those typed in dsh itself have no `via`. */
const ATELIER = { ...USER, via: 'atelier' };
const STOPPED = 'The user stopped this command.';
/** How long a new chat waits for its MCP servers, in milliseconds. */
const CONNECTING = 10_000;
/** How long stopping waits for a workflow in the background, in milliseconds. */
const PATIENCE = 30_000;
/** How long stopping one subagent or command waits for its end, in milliseconds. */
const ENDING = 5000;

/** The first line of a goal, which can be a page long. */
const inShort = ({ objective }) => {
  const [line] = objective.trim().split('\n');
  return line.length > 200 ? `${line.slice(0, 199)}…` : line;
};

const GOALS = {
  create: (goal) => `Goal set: ${inShort(goal)}`,
  edit: (goal) => `Goal changed: ${inShort(goal)}`,
  pause: () => 'Goal paused',
  resume: () => 'Goal resumed',
  complete: () => 'Goal complete',
  block: ({ blockedReason }) => `Goal blocked: ${blockedReason.message}`,
  clear: () => 'Goal cleared',
};

/** dsh asks the model to go on with a goal, round by round. */
const isRound = ({ source }) => source.kind === 'goal' && source.round > 0;

export class Chat {
  constructor({ ctx, line }, id, cwd) {
    this.ctx = ctx;
    this.line = line;
    this.id = id;
    this.cwd = cwd;
    this.main = new Thread(this, id);
    this.threads = new Map([[id, this.main]]);
    /** Commands that run as jobs, by the job's id. */
    this.jobs = new Map();
    /** Commands left running, and how the ones that ended did. */
    this.left = new Set();
    this.settled = new Map();
    this.workflows = new Map();
    /** Messages of the user's that are not in the conversation yet, by id. */
    this.unread = new Map();
    /** The main agent's MCP tools, which its subagents use too. */
    this.tools = [];
    /** Everything Atelier is told, in order. */
    this.told = Promise.resolve();
  }

  get session() {
    return this.agent.session;
  }

  // Opening and closing.

  /** `make(setup)` is one of dsh's ways to start an agent, and `leaveOut` the user's servers this chat goes without. */
  async open(servers, leaveOut, make) {
    const own = (await added()).filter(({ name }) => !leaveOut.includes(name));
    this.handle = await ready(() =>
      make(async (agentCtx) => {
        installModelSelection(agentCtx);
        this.missing = await connect(agentCtx, this.cwd, servers, own, CONNECTING);
      })
    );
    this.agent = this.handle.agent;
    this.main.agent = this.agent;
    this.toolsChanged();
    // A chat that was moved, or its fork, would go on in the folder it began in.
    await this.ctx.get('workingDirectory').set(this.agent, this.cwd);
    const past = await this.session.readEvents();
    if (this.mode() === PLAN) this.before = this.modeBeforePlan(past);
    for (const event of past) this.track(event);
    this.keep();
    this.dropRounds();
    await this.ctx.sessions.flush(this.session);
  }

  async state() {
    return { sessionId: this.id, modes: this.modes(), configOptions: await options(this.ctx, this.agent.model.current()) };
  }

  async close() {
    await this.cancel();
    await this.agent.whenIdle();
    await this.told;
    await this.ctx.subagents.drainDescendants([this.agent]);
    await this.ctx.sessions.flush(this.session);
    await this.handle.dispose();
  }

  // What Atelier is told.

  /** `update` is an update, or makes one that takes a moment. */
  send(id, update) {
    const thread = this.threads.get(id);
    if (thread.held) {
      thread.held.push(update);
      return;
    }
    if (thread.hidden && !thread.place) return;
    this.told = this.told
      .then(async () => {
        const made = typeof update === 'function' ? await update() : update;
        this.line.notify('session/update', { sessionId: id, update: placed(made, thread.place) });
      })
      .catch(report);
  }

  tell(atelier) {
    this.main.send({ sessionUpdate: 'session_info_update', _meta: { atelier } });
  }

  async commands() {
    const known = await this.ctx.commands.list(this.agent);
    return known.filter(({ name }) => !LEFT_OUT.includes(name));
  }

  /** dsh's own commands, and the skills that a user can run by name. dsh finds the skill in the message itself. */
  tellCommands() {
    this.main.send(async () => {
      const commands = await this.commands();
      const skills = await this.ctx.skills.list({ cwd: this.cwd, scope: this.agent });
      const runs = skills.filter(({ name, invocation }) => invocation.userInvocable && !commands.some((one) => one.name === name));
      const availableCommands = [...commands, ...runs].map(({ name, description, input }) => ({
        name,
        description,
        ...(input?.hint ? { input: { hint: input.hint } } : {}),
      }));
      return { sessionUpdate: 'available_commands_update', availableCommands };
    });
  }

  tellMissing() {
    if (this.missing.length) this.tell({ note: `MCP servers not connected yet: ${this.missing.join(', ')}` });
  }

  toolsChanged() {
    if (this.agent) this.tools = this.ctx.tools.getAll(this.agent).filter(({ name }) => isMcp(name));
  }

  /** dsh gives a subagent none of the tools that its main agent alone has. */
  shareTools({ ctx }) {
    ctx.tools.include({ getAll: () => this.tools, get: (name) => this.tools.find((tool) => tool.name === name) });
  }

  tellContext() {
    this.main.send(async () => ({
      sessionUpdate: 'usage_update',
      used: await this.filled(),
      size: this.session.requestContext()?.contextWindow ?? 0,
    }));
  }

  noSandbox({ message }) {
    if (this.saidNoSandbox) return;
    this.saidNoSandbox = true;
    const why = /Runner failure: (.+)/s.exec(message)?.[1] ?? 'This computer has none that works.';
    const way = process.platform === 'linux' ? 'Install bubblewrap (bwrap) to run them.' : why;
    this.tell({ note: `Commands need a sandbox in this permission mode. ${way}` });
  }

  /** The model can set itself a goal, and then works on by itself until it is met. */
  goal({ operation, goal }) {
    // The user's own command answers with what it changed.
    if (this.commanding) return;
    this.tell({ note: GOALS[operation](goal) });
  }

  /** How full the context window is, as dsh measures it to decide whether to compact. */
  async filled() {
    return (await this.ctx.get('tokenMeter').measure(this.session)).totalTokens;
  }

  async breakdown() {
    return {
      used: await this.filled(),
      size: this.session.requestContext()?.contextWindow,
      compactsAt: await compactsAt(this.ctx, this.session.requestHeader()?.config),
      parts: this.ctx.sessionProjections.getProjections(this.session).values.contextBreakdown,
    };
  }

  // Permission modes.

  mode() {
    return this.ctx.permissionPresets.current(this.session);
  }

  modes() {
    return { currentModeId: this.mode(), availableModes: Object.keys(MODES).map((id) => ({ id, name: id })) };
  }

  setMode(mode) {
    if (!Object.hasOwn(MODES, mode)) throw new Refused(INVALID, `DeepSeek has no permission mode named "${mode}".`);
    if (mode === this.mode()) return;
    this.allow(mode);
    this.ctx.planMode.set(this.agent, mode === PLAN);
  }

  /** Subagents at work lose what the chat no longer allows. They never gain anything. */
  allow(mode) {
    const before = this.mode();
    if (mode === PLAN) this.before = before;
    this.ctx.permissionPresets.set(this.session, mode);
    const width = (one) => WIDTH.indexOf(MODES[one]);
    if (width(mode) >= width(before)) return;
    for (const { agent, working } of this.threads.values()) {
      if (working && agent) setSandboxMode(agent.session, MODES[mode]);
    }
  }

  /** The user approved a plan, so the chat returns to the mode it planned in. */
  planned({ active }) {
    if (active || this.mode() !== PLAN) return;
    this.allow(this.before ?? USUAL);
    this.main.send({ sessionUpdate: 'current_mode_update', currentModeId: this.mode() });
  }

  /** For a chat that was planning when it was opened again. */
  modeBeforePlan(events) {
    const chosen = events.filter(({ type }) => type === 'permission/preset').map(({ data }) => data.preset);
    return chosen.findLast((name) => name !== PLAN && Object.hasOwn(MODES, name));
  }

  // The model.

  async setOption(option, value) {
    this.agent.model.select(await changed(this.ctx, this.agent.model.current(), option, value));
    return { configOptions: await options(this.ctx, this.agent.model.current()) };
  }

  /** The account may have been signed in or out since the last message. */
  async routed() {
    const choice = this.agent.model.current();
    const provider = await signedIn(this.ctx);
    if (choice.provider !== provider) this.agent.model.select({ ...choice, provider });
    return { ...choice, provider };
  }

  // The turn.

  async prompt(blocks) {
    if (this.turn) throw new Refused(INVALID, 'DeepSeek is still answering the last message.');
    const turn = {};
    turn.stopped = new Promise((done) => {
      turn.stop = done;
    });
    this.turn = turn;
    try {
      // Until then a stop ends whatever starts.
      await this.stopping;
      const message = await this.message(blocks);
      await this.accepts(message, await this.routed());
      if (!(await this.command(turn, spoken(blocks), message.content))) {
        turn.message = message;
        this.waitingFirst();
        if (turn.cancelling) this.agent.inject(message);
        else this.agent.followup(message);
      }
      await this.settles(turn);
      await turn.cancelling;
      await this.told;
      if (turn.cancelling) return this.answer('cancelled');
      const failure = turn.failure ?? (await expired(this.ctx, turn.reason));
      if (failure) throw new Refused(INTERNAL, coded(failure));
      return this.answer(REASONS[turn.reason ?? 'completed'] ?? 'end_turn');
    } finally {
      this.turn = undefined;
    }
  }

  // Messages the model has not read.

  /** A message is read once it is in the conversation, or when a hook of the user's refuses it. */
  track({ type, data }) {
    if (type === 'user/message') this.unread.delete(data.id);
    else if (type === 'turn/end' && data.reason.kind === 'blocked') this.unread.clear();
    else if (type === 'agent/inbox/spliced') {
      for (const message of data.inserted) if (message.source.via === ATELIER.via) this.unread.set(message.id, message);
    }
  }

  /**
   * dsh drops what is unread when an agent is stopped or closed. Atelier shows
   * those messages as sent, so they are read with the next one. Nothing may be
   * at work: a message that is just being taken would be read twice.
   */
  keep() {
    for (const message of [...this.unread.values()]) {
      this.agent.inbox.remove(message.id);
      this.agent.inject(message);
    }
  }

  /**
   * dsh would read a message whose turn failed or was stopped after the next
   * one, in a turn of its own, or never.
   */
  waitingFirst() {
    if (this.agent.status === 'idle') this.keep();
    for (const message of [...this.agent.inbox.nextTurn]) {
      if (!isRound(message) && this.agent.inbox.remove(message.id)) this.agent.inject(message);
    }
  }

  /** A goal's round that still waits when nothing is at work never runs, and dsh refuses whatever comes with it. */
  dropRounds() {
    for (const message of [...this.agent.inbox.nextTurn]) if (isRound(message)) this.agent.inbox.remove(message.id);
  }

  /** What a turn of dsh's own used, or one that failed, is counted with the next answer. */
  answer(stopReason) {
    return { stopReason, usage: acpUsage(this.main.spent()) };
  }

  /** A message that starts with a command of dsh's own runs it. */
  async command(turn, text, content) {
    const name = /^\/([\w-]+)/.exec(text)?.[1];
    if (!name || !(await this.commands()).some((one) => one.name === name)) return false;
    if (turn.cancelling) return true;
    const stopped = new AbortController();
    void turn.stopped.then(() => stopped.abort());
    turn.number = 0;
    const attached = content.filter(({ type }) => type !== 'text');
    this.waitingFirst();
    this.commanding = true;
    const done = await this.ctx.commands.execute(this.agent, text.trim(), attached, stopped.signal).finally(() => {
      this.commanding = false;
    });
    if (!done) return false;
    if (done.result.text && !turn.compacted) this.main.say('agent_message_chunk', `command:${done.commandId}`, done.result.text);
    return true;
  }

  /** The main agent has stopped, and no subagent is left that will wake it. */
  async settles(turn) {
    for (;;) {
      await Promise.race([this.agent.whenIdle(), turn.stopped]);
      if (turn.cancelling) return;
      if (this.working().some(({ hidden }) => !hidden) || this.runs().length) this.tell({ turnPhase: 'waiting_for_agents' });
      const waited = await Promise.race([this.ctx.subagents.waitForTreeWork(this.agent), turn.stopped]);
      if (turn.cancelling) return;
      if (!waited && this.agent.status === 'idle') return;
    }
  }

  /**
   * The user reviews a plan. What they want changed is a message of its own,
   * which can come before their answer, so messages are kept meanwhile. `ask`
   * gets a function that waits up to `patience` for one, and gives them all.
   */
  async reviewing(ask) {
    let kept = [];
    let said;
    const words = new Promise((done) => {
      said = done;
    });
    this.review = (message) => {
      kept.push(message);
      said();
    };
    try {
      return await ask(async (patience) => {
        await Promise.race([words, wait(patience), ...(this.turn ? [this.turn.stopped] : [])]);
        // Their answer is only words, so a message with an image stays a message.
        const isText = ({ content }) => content.every(({ type }) => type === 'text');
        const texts = kept.filter(isText);
        kept = kept.filter((message) => !isText(message));
        return texts.map(({ content }) => spoken(content)).join('\n\n');
      });
    } finally {
      this.review = undefined;
      for (const message of kept) {
        // After a stop it is read with the next message, and starts nothing.
        if (this.stopping) this.agent.inject(message);
        else this.interject(message);
      }
    }
  }

  async message(blocks) {
    return createUserMessage({ content: await heard(this.ctx, blocks), source: ATELIER });
  }

  /** Refuses a message that the chosen model cannot be sent. It is not kept, because the user sends it again. */
  async accepts({ content }, choice) {
    const why = await unreadable(this.ctx, choice, content);
    if (why) throw new Refused(INVALID, `${why} Choose another model, then send it again.`);
  }

  async steer(blocks) {
    const message = await this.message(blocks);
    await this.accepts(message, this.agent.model.current());
    if (this.review) {
      this.review(message);
      return;
    }
    // Atelier keeps a message that is refused, and sends it after the stop.
    if (this.stopping) throw new Refused(INVALID, 'DeepSeek is being stopped.');
    this.interject(message);
  }

  /** The turn that runs reads it next. */
  interject(message) {
    this.waitingFirst();
    this.agent.steer(message);
  }

  /** Stop everything. Only the user's own messages are left, for the next turn. */
  cancel() {
    const { turn } = this;
    this.stopping ??= this.stop().finally(() => {
      this.stopping = undefined;
    });
    if (turn) {
      turn.cancelling ??= this.stopping;
      turn.stop();
    }
    return this.stopping;
  }

  /** A subagent that is stopped tells the main agent, which must not start again on it. */
  async stop() {
    const { agent } = this;
    agent.cancel(USER);
    // A workflow in the background would go on with its next agents.
    const jobs = this.runs().filter(({ call }) => call.job);
    for (const run of jobs) run.stop();
    for (const helper of this.working()) this.halt(helper);
    // dsh wakes the main agent for a job that ends, unless somebody waits for it.
    await Promise.all(jobs.map(({ call, thread }) => this.ctx.jobs.wait(call.job, PATIENCE, thread.id)));
    await agent.whenIdle();
    await this.ctx.subagents.waitForTreeWork(agent);
    agent.cancel(USER);
    await agent.whenIdle();
    this.keep();
  }

  /** Stop everything, and the commands left running too. */
  async stopAll() {
    const stopped = this.cancel();
    for (const id of this.left) this.ctx.jobs.kill(id, this.jobs.get(id).thread.id, STOPPED);
    await stopped;
    for (let left = ENDING; this.left.size && left > 0; left -= 50) await wait(50);
    if (this.left.size) throw new Refused(INTERNAL, 'A command did not end.');
    // The end of a command wakes the agent that started it.
    await this.cancel();
    await this.told;
    return {};
  }

  /** dsh's own way to interrupt a subagent keeps its unread messages, and then never says that it ended. */
  halt({ agent }) {
    agent?.cancel(USER);
  }

  /** Stop the main agent alone. Its subagents go on, and what they report still reaches it. */
  stopMain() {
    // Then nothing would go on, and Atelier stops everything instead.
    if (this.stopping || !(this.working().length || this.runs().length)) throw new Refused(INVALID, 'No subagent is at work.');
    this.agent.cancel(USER, { keepInbox: true });
    return { stopped: 1, kept: 0 };
  }

  /** Stop one subagent, one workflow, or one command left running. dsh tells the agent that started it. */
  async stopHelper(id) {
    const run = () => this.runs().find((one) => one.id === id);
    const atWork = () => Boolean(run() || this.left.has(id) || this.threads.get(id)?.working);
    if (!atWork()) throw new Refused(INVALID, 'This has already ended.');
    if (run()) run().stop();
    else if (this.left.has(id)) this.ctx.jobs.kill(id, this.jobs.get(id).thread.id, STOPPED);
    else this.halt(this.threads.get(id));
    // Atelier closes its row with the answer, and what it used is told with its end.
    for (let left = ENDING; atWork() && left > 0; left -= 50) await wait(50);
    await this.told;
  }

  /** The workflows under way. */
  runs() {
    return [...this.workflows.values()].filter(({ over }) => !over);
  }

  working() {
    return [...this.threads.values()].filter(({ working }) => working);
  }

  /** dsh starts a turn of its own when something it left running ends. */
  status(status) {
    if (status === 'idle') this.dropRounds();
    if (status === 'running' && !this.turn) {
      this.alone = true;
      this.tell({ cycle: 'running' });
    } else if (status === 'idle' && this.alone) {
      this.alone = false;
      this.tell({ cycle: 'idle' });
    }
  }

  claimed({ message, turn }) {
    if (this.turn && message.id === this.turn.message?.id) this.turn.number = turn;
  }

  ends({ turn, reason }) {
    const mine = this.turn;
    if (reason.kind !== 'error') {
      if (!mine) void expired(this.ctx, reason.kind).then((error) => error && this.fails(turn, error), report);
      if (!mine || !(turn >= mine.number)) return;
      mine.reason = reason.kind;
      mine.failure = undefined;
    } else {
      this.fails(turn, reason.error);
    }
  }

  fails(turn, error) {
    if (!this.turn) this.tell({ failure: coded(error ?? 'The turn failed.') });
    else if (turn >= this.turn.number) this.turn.failure = error ?? 'The turn failed.';
  }

  // What dsh reports.

  event(thread, event) {
    const { type, data } = event;
    thread.event(event);
    thread.run?.tell();
    if (type === 'assistant/message' || type === 'tool/call') this.tellUsed(thread);
    switch (type) {
      case 'subagent/descriptor':
        thread.label = data.label;
        break;
      case 'subagent/catalog':
        this.listed(thread, data);
        break;
      default:
        if (thread === this.main) this.mainEvent(type, data);
    }
  }

  mainEvent(type, data) {
    this.track({ type, data });
    switch (type) {
      case 'assistant/message':
        this.tellContext();
        break;
      case 'turn/end':
        this.ends(data);
        break;
      case 'session/title':
        // dsh's own first title is only the beginning of the message.
        if (data.source.kind === 'provider') this.main.send({ sessionUpdate: 'session_info_update', title: data.title });
        break;
      case 'plan/mode':
        // The session takes no other event while it reports this one.
        queueMicrotask(() => this.planned(data));
        break;
      case 'llm/retry':
        this.tell({ retrying: true });
        break;
      case 'goal/change':
        this.goal(data);
        break;
      case 'compaction/start':
        this.main.send({ sessionUpdate: 'compaction_update', compactionId: data.compactionId, status: 'in_progress' });
        break;
      case 'compaction/end':
        this.main.send({
          sessionUpdate: 'compaction_update',
          compactionId: data.compactionId,
          status: data.error ? 'failed' : 'completed',
        });
        if (this.turn && !data.error) this.turn.compacted = true;
        this.tellContext();
        break;
      default:
    }
  }

  /** A subagent appears. Its updates wait until it is known whose it is. */
  child(session, parent) {
    const thread = new Thread(this, session.header.id, parent);
    thread.held = [];
    this.threads.set(thread.id, thread);
    return thread;
  }

  /** The parent's list has a new subagent: the model's own, or an agent of a workflow, which shows them itself. */
  listed(parent, { childId, label, name }) {
    const child = this.threads.get(childId);
    if (!child) return;
    child.name = name;
    child.label = label;
    const call = parent.asked(label);
    if (call) {
      call.child = childId;
      this.show(child, false);
    } else {
      child.concealed = true;
    }
  }

  /** It is known whose this agent is, so what it did meanwhile is sent. */
  release(child) {
    const { held } = child;
    child.held = undefined;
    for (const update of held ?? []) this.send(child.id, update);
  }

  show(child, again) {
    if (!child.hidden) {
      child.parent.send({
        sessionUpdate: 'subagent_spawned',
        subagentSessionId: child.id,
        name: child.name ?? 'subagent',
        task: child.label ?? child.name ?? 'subagent',
        ...(again ? { _meta: { 'atelier.dev/resumed': true } } : {}),
      });
    }
    this.release(child);
  }

  helperStarts({ id }) {
    const child = this.threads.get(id);
    if (!child) return;
    child.working = true;
    child.failure = undefined;
    child.began = Date.now();
    if (child.held && !child.hidden && (child.shown || this.knew(child))) this.show(child, true);
  }

  /** A subagent from before the chat was opened again is in its parent's list already. */
  knew(child) {
    const parent = child.parent.agent;
    if (!parent) return false;
    const list = this.ctx.sessionProjections.getProjections(parent.session).values.subagentCatalog ?? [];
    const known = list.find(({ id }) => id === child.id);
    if (known) Object.assign(child, { name: known.name, label: known.label });
    return Boolean(known);
  }

  /** What a subagent used so far. */
  tellUsed(child) {
    if (!child.working || child.hidden) return;
    child.parent.send({
      sessionUpdate: 'async_task_progress',
      asyncTaskId: child.id,
      usage: { durationMs: child.worked() * 1000, totalTokens: child.usage.total, toolUses: child.count },
    });
  }

  helperEnds({ id, stopReason }) {
    const child = this.threads.get(id);
    if (!child?.working) return;
    child.seconds = child.worked();
    child.working = false;
    child.shown = true;
    if (child.hidden) return;
    if (child.held) this.show(child, false);
    child.parent.send({
      sessionUpdate: 'subagent_state_update',
      subagentSessionId: id,
      state: HELPER_ENDED[stopReason] ?? 'failed',
      ...(child.failure ? { detail: child.failure } : {}),
      _meta: {
        'atelier.dev/usage': {
          ...acpUsage(child.usage),
          seconds: Math.round(child.seconds),
          tokens: child.usage.total,
          calls: child.count,
          model: child.agent?.model.current()?.model,
          includedInPromptUsage: false,
        },
      },
    });
    child.held = [];
  }

  job(event) {
    if (event.type === 'output') {
      const job = this.jobs.get(event.id);
      // dsh tells the last of it once more after the end.
      if (!job || this.settled.has(event.id)) return;
      job.thread.reads(job.call);
      job.thread.prints(job.call);
    } else if (event.type === 'settled' && this.jobs.has(event.job.id)) {
      this.settled.set(event.job.id, event.job);
      this.tellLeft(event.job.id);
    }
  }

  /** A command outlives its call, which has said so unless nobody sees that call. */
  leftRunning(thread, { id, value, input }) {
    this.left.add(value.jobId);
    if (thread.hidden && !thread.place) {
      this.main.send({
        sessionUpdate: 'async_task_spawned',
        asyncTaskId: value.jobId,
        toolCallId: id,
        taskType: 'shell',
        description: purpose(input),
      });
    }
    this.tellLeft(value.jobId);
  }

  tellLeft(id) {
    const ended = this.settled.get(id);
    if (!ended || !this.left.delete(id)) return;
    const { call, thread } = this.jobs.get(id);
    thread.exited(call, ended);
    const state = ended.status === 'completed' && ended.exitCode ? 'failed' : ended.status;
    this.main.send({
      sessionUpdate: 'async_task_state_update',
      asyncTaskId: id,
      state: state === 'killed' ? 'stopped' : state,
      ...(ended.detail ? { summary: ended.detail } : {}),
    });
    this.forget(id);
  }

  forget(job) {
    this.jobs.delete(job);
    this.settled.delete(job);
  }
}
