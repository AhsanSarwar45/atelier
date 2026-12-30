// A workflow's progress: its phases, and what each of its agents does.

import { acpUsage, added, NO_USAGE } from './usage.mjs';

/** How often progress is sent, in milliseconds. */
const PACE = 500;

const ENDED = { completed: 'completed', cancelled: 'stopped' };
const STOPPED = 'The user stopped this workflow.';

export class Workflow {
  constructor(thread, id, call) {
    const { name, description, phases } = call.input.meta ?? {};
    this.thread = thread;
    this.call = call;
    this.id = id;
    this.phases = (phases ?? []).map(({ title }) => title);
    this.agents = [];
    this.usage = NO_USAGE;
    this.began = Date.now();
    this.send({
      sessionUpdate: 'async_task_spawned',
      asyncTaskId: id,
      toolCallId: call.id,
      taskType: 'workflow',
      name,
      description: description ?? name,
    });
  }

  /** One that an agent of another workflow runs counts with that agent, and has no row. */
  send(update) {
    if (!this.thread.hidden) this.thread.send(update);
  }

  /** The id of an agent, which no other workflow has. */
  place(seq) {
    return `${this.id}:${seq}`;
  }

  phase(title) {
    this.index(title);
    this.tell();
  }

  index(title) {
    if (title === undefined) return null;
    if (!this.phases.includes(title)) this.phases.push(title);
    return this.phases.indexOf(title);
  }

  started({ seq, label, phase, childId }) {
    const { chat, hidden } = this.thread;
    const thread = chat.threads.get(childId);
    if (thread) {
      thread.run = this;
      if (!hidden) thread.place = this.place(seq);
      chat.release(thread);
    }
    this.agents.push({
      id: this.place(seq),
      label,
      phase: this.index(phase),
      state: 'running',
      startedAt: Date.now(),
      thread,
    });
    if (Date.now() - (this.sent ?? 0) < PACE) this.tell();
    else this.now();
  }

  finished({ seq, outcome }) {
    const agent = this.agents.find(({ id }) => id === this.place(seq));
    if (!agent) return;
    agent.seconds = (Date.now() - agent.startedAt) / 1000;
    // One that was stopped with its workflow neither finished nor failed.
    if (outcome !== 'cancelled') agent.state = outcome === 'completed' ? 'done' : 'failed';
    this.tell();
  }

  uses(usage) {
    this.usage = added(this.usage, usage);
    if (this.thread.hidden) this.thread.uses(usage);
  }

  /** Something changed, here or in what one of the agents does. */
  tell() {
    if (this.over) return;
    this.due ??= setTimeout(() => this.now(), PACE);
  }

  get calls() {
    return this.agents.reduce((sum, { thread }) => sum + (thread?.count ?? 0), 0);
  }

  now() {
    clearTimeout(this.due);
    this.due = undefined;
    this.sent = Date.now();
    const agents = this.agents.map(({ thread, ...agent }) => ({
      seconds: (Date.now() - agent.startedAt) / 1000,
      ...agent,
      model: thread?.agent?.model.current()?.model ?? null,
      tokens: thread?.usage.total ?? 0,
      calls: thread?.count ?? 0,
      doing: agent.state === 'running' ? (thread?.doing ?? null) : null,
      result: agent.state === 'running' ? null : (thread?.said ?? null),
    }));
    const workflow = { phases: this.phases.map((title, index) => ({ index, title })), agents };
    this.send({
      sessionUpdate: 'async_task_progress',
      asyncTaskId: this.id,
      usage: { durationMs: Date.now() - this.began, totalTokens: this.usage.total, toolUses: this.calls },
      _meta: { atelier: { workflow } },
    });
    return workflow;
  }

  /** Stop it with its agents. One in the background is a job, and any other ends with its call. */
  stop() {
    const { call, thread } = this;
    if (call.job) thread.chat.ctx.jobs.kill(call.job, thread.id, STOPPED);
    else call.stop.abort(new Error(STOPPED));
  }

  ended({ stopReason, error }) {
    this.over = true;
    const workflow = this.now();
    this.send({
      sessionUpdate: 'async_task_state_update',
      asyncTaskId: this.id,
      state: ENDED[stopReason] ?? 'failed',
      ...(error ? { summary: error.message ?? String(error) } : {}),
      _meta: {
        atelier: { workflow },
        'atelier.dev/usage': {
          ...acpUsage(this.usage),
          seconds: Math.round((Date.now() - this.began) / 1000),
          tokens: this.usage.total,
          calls: this.calls,
          includedInPromptUsage: false,
        },
      },
    });
  }
}
