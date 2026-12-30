// A workflow's progress: its phases, and what each of its agents does.

import { acpUsage, added, NO_USAGE } from './usage.mjs';

/** How often progress is sent, in milliseconds. */
const PACE = 500;

const ENDED = { completed: 'completed', cancelled: 'stopped' };

export class Workflow {
  constructor(thread, id, call) {
    const { name, description, phases } = call.input.meta ?? {};
    this.thread = thread;
    this.id = id;
    this.phases = (phases ?? []).map(({ title }) => title);
    this.agents = [];
    this.usage = NO_USAGE;
    this.began = Date.now();
    thread.send({
      sessionUpdate: 'async_task_spawned',
      asyncTaskId: id,
      toolCallId: call.id,
      taskType: 'workflow',
      name,
      description: description ?? name,
    });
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
    const thread = this.thread.chat.threads.get(childId);
    if (thread) thread.run = this;
    this.agents.push({
      id: String(seq),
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
    const agent = this.agents.find(({ id }) => id === String(seq));
    if (!agent) return;
    agent.state = outcome === 'completed' ? 'done' : 'failed';
    agent.seconds = (Date.now() - agent.startedAt) / 1000;
    this.tell();
  }

  uses(usage) {
    this.usage = added(this.usage, usage);
    if (this.thread.hidden) this.thread.uses(usage);
  }

  /** Something changed, here or in what one of the agents does. */
  tell() {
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
    this.thread.send({
      sessionUpdate: 'async_task_progress',
      asyncTaskId: this.id,
      usage: { durationMs: Date.now() - this.began, totalTokens: this.usage.total, toolUses: this.calls },
      _meta: { atelier: { workflow } },
    });
    return workflow;
  }

  ended({ stopReason, error }) {
    const workflow = this.now();
    this.thread.send({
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
