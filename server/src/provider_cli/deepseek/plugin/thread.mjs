// What one agent does, as Atelier shows it: the chat's main agent, or a
// subagent of it.

import { randomUUID } from 'node:crypto';

import { shown } from './content.mjs';
import { words } from './dsh.mjs';
import { checklist, described, diffs, HELPERS, input, isCommand, PLAN, printed, purpose, title, TODO, tool, wentWrong, WORKFLOW } from './tools.mjs';
import { added, NO_USAGE } from './usage.mjs';
import { Workflow } from './workflow.mjs';

/** The most of a command's output that is sent. The end of it matters most. */
const OUTPUT = 200_000;
/** How often a running command's output is sent, in milliseconds, and that of one left running. */
const PACE = 200;
const SLOW_PACE = 2000;

/** An update or a call of a workflow's agent, which `place` names. */
export const placed = (update, place) =>
  place ? { ...update, _meta: { ...update._meta, atelier: { ...update._meta?.atelier, workflowAgent: place } } } : update;

export class Thread {
  constructor(chat, id, parent) {
    this.chat = chat;
    this.id = id;
    this.parent = parent;
    /** Calls under way, by id. */
    this.calls = new Map();
    /** The messages of the answer that is coming, once some of it was sent. */
    this.answer = undefined;
    this.usage = NO_USAGE;
    /** How many calls it made. */
    this.count = 0;
  }

  /**
   * An agent of a workflow is not a subagent of the chat, and neither is one
   * under it. `place` is the agent's id in its workflow, which shows what it did.
   */
  get hidden() {
    return this.concealed || Boolean(this.parent?.hidden);
  }

  /** The agent that shows what this one does: itself, or the agent of a workflow it works for. */
  get visible() {
    return this.hidden && !this.place && this.parent ? this.parent.visible : this;
  }

  /** How long a subagent has worked, in seconds. It can be started more than once. */
  worked() {
    return (this.seconds ?? 0) + (Date.now() - this.began) / 1000;
  }

  /** What was used since the last time this was asked. */
  spent() {
    const { usage } = this;
    this.usage = NO_USAGE;
    return usage;
  }

  /** What a workflow's agent uses counts with the workflow, and what is under such an agent with the agent. */
  uses(usage) {
    this.usage = added(this.usage, usage);
    if (this.run) this.run.uses(usage);
    else if (this.parent?.hidden) this.parent.uses(usage);
  }

  send(update) {
    this.chat.send(this.id, update);
  }

  say(kind, messageId, text) {
    this.send({ sessionUpdate: kind, messageId, content: { type: 'text', text } });
  }

  stream({ type, chunk }) {
    if (type === 'start') this.again();
    if (type !== 'chunk' || !chunk.text) return;
    const thought = chunk.type === 'reasoning-delta';
    if (!thought && chunk.type !== 'text-delta') return;
    // dsh counts its attempts anew when a conversation is opened again, so the name is not theirs.
    this.answer ??= { name: randomUUID(), sent: new Set() };
    const messageId = `${this.answer.name}:${chunk.index}`;
    this.answer.sent.add(messageId);
    this.say(thought ? 'agent_thought_chunk' : 'agent_message_chunk', messageId, chunk.text);
  }

  /** An answer that broke off is asked for again, and comes from its beginning. */
  again() {
    if (!this.answer) return;
    this.send({ sessionUpdate: 'session_info_update', _meta: { atelier: { takenBack: [...this.answer.sent] } } });
    this.answer = undefined;
  }

  event({ type, data }) {
    switch (type) {
      case 'assistant/message':
        this.answered(data);
        break;
      case 'turn/end':
        // What came of an answer that was not asked for again stays.
        this.answer = undefined;
        break;
      case 'tool/call':
        this.called(data);
        break;
      case 'tool/result':
        this.finished(data);
        break;
      case 'job/registered':
        this.running(data);
        break;
      case 'tool-workflow/run-start':
        this.workflow(data);
        break;
      default:
    }
  }

  answered({ message, usage }) {
    if (!this.answer) {
      message.content.forEach((block, at) => {
        if (!block.text) return;
        if (block.type === 'text') this.say('agent_message_chunk', `${message.id}:${at}`, block.text);
        if (block.type === 'reasoning') this.say('agent_thought_chunk', `${message.id}:${at}`, block.text);
      });
    }
    this.answer = undefined;
    const text = message.content.filter((block) => block.type === 'text').map((block) => block.text);
    if (text.length) this.said = text.join('\n');
    if (usage) this.uses(usage);
  }

  called({ callId, name, arguments: given }) {
    const call = { id: callId, name, input: input(given), output: '', read: 0 };
    this.calls.set(callId, call);
    this.count += 1;
    this.doing = title(call);
    if (name !== TODO && name !== PLAN && !this.spawns(call)) this.start(call);
  }

  /** The subagent this call starts is shown for it. */
  spawns({ name }) {
    return HELPERS.includes(name) && !this.hidden;
  }

  start(call) {
    this.send({
      sessionUpdate: 'tool_call',
      ...described(call),
      status: 'in_progress',
      _meta: {
        atelier: tool(call),
        ...(isCommand(call) ? { terminal_info: { terminal_id: call.id } } : {}),
      },
    });
  }

  /** A call became a job. A command prints while it runs. */
  running({ jobId, toolCall }) {
    const call = toolCall && this.calls.get(toolCall.callId);
    if (!call) return;
    call.job = jobId;
    if (isCommand(call)) this.chat.jobs.set(jobId, { call, thread: this });
  }

  /**
   * `next` runs a call. dsh refuses a command that the model did not describe,
   * and a workflow that its call waits for can be stopped alone.
   */
  async runs(exec, next) {
    const call = this.calls.get(exec.callId);
    if (call && isCommand(call)) exec.arguments = { ...exec.arguments, description: purpose(call.input) };
    if (call?.name !== WORKFLOW) return next();
    const { signal } = exec;
    call.stop = new AbortController();
    exec.signal = AbortSignal.any([signal, call.stop.signal]);
    try {
      return await next();
    } finally {
      exec.signal = signal;
    }
  }

  /** What a job of this agent printed since the last time. */
  reads(call) {
    const { chunks, next } = this.chat.ctx.jobs.readAt(call.job, call.read, this.id);
    call.read = next;
    call.output = (call.output + chunks.map(({ text }) => text).join('')).slice(-OUTPUT);
  }

  /** The output of a running command so far, sent once in a while. */
  prints(call) {
    call.due ??= setTimeout(() => {
      call.due = undefined;
      this.send({ sessionUpdate: 'tool_call_update', toolCallId: call.id, _meta: { terminal_output: { terminal_id: call.id, data: call.output } } });
    }, this.chat.left.has(call.job) ? SLOW_PACE : PACE);
  }

  /** The end of a command left running, which its call did not wait for. */
  exited(call, { exitCode, detail }) {
    clearTimeout(call.due);
    this.reads(call);
    this.send({
      sessionUpdate: 'tool_call_update',
      toolCallId: call.id,
      _meta: {
        terminal_output: { terminal_id: call.id, data: call.output },
        terminal_exit: { terminal_id: call.id, exit_code: exitCode, signal: /^signal: (\w+)/.exec(detail)?.[1] },
      },
    });
  }

  /** dsh tells the plain result just before the one for the model. */
  result({ callId }, { value }) {
    const call = this.calls.get(callId);
    if (call) call.value = value;
  }

  finished({ message, error, meta }) {
    const call = this.calls.get(message.toolCallId);
    if (!call) return;
    this.calls.delete(call.id);
    clearTimeout(call.due);
    call.due = undefined;
    const failed = Boolean(message.isError) || wentWrong(call.value);
    if (call.name === PLAN) return;
    if (call.name === TODO) {
      if (!failed) this.send({ sessionUpdate: 'plan', entries: checklist(call.input) });
      return;
    }
    if (this.spawns(call)) {
      if (!failed) return;
      this.start(call);
    }
    if (error?.code === 'SANDBOX_UNAVAILABLE') this.chat.noSandbox(error);
    this.send(async () => ({
      sessionUpdate: 'tool_call_update',
      toolCallId: call.id,
      status: failed ? 'failed' : 'completed',
      content: [...diffs(meta), ...(await shown(this.chat.ctx, message.content).catch((why) => [
        { type: 'content', content: { type: 'text', text: words(why) } },
      ]))],
      ...(isCommand(call) ? { _meta: this.ended(call) } : {}),
    }));
    if (isCommand(call) && call.value?.jobId) this.chat.leftRunning(this, call);
    else this.chat.forget(call.job);
  }

  ended({ id, value, output, input: given }) {
    if (value?.jobId) {
      return {
        atelier: { leftRunning: { id: value.jobId, what: purpose(given) } },
        terminal_output: { terminal_id: id, data: output },
      };
    }
    if (value?.kind !== 'foreground') return {};
    const data = output || printed(value);
    return {
      ...(data ? { terminal_output: { terminal_id: id, data: data.slice(-OUTPUT) } } : {}),
      terminal_exit: { terminal_id: id, exit_code: value.exitCode, signal: value.signal },
    };
  }

  /** The oldest call for a subagent with this description that has none yet. */
  asked(label) {
    const calls = [...this.calls.values()].filter((call) => HELPERS.includes(call.name) && !call.child);
    return calls.find((call) => call.input.description === label);
  }

  workflow({ runId, name }) {
    const call = [...this.calls.values()].find(
      (one) => one.name === WORKFLOW && !one.run && (one.input.meta?.name ?? name) === name
    );
    if (!call) return;
    call.run = runId;
    this.chat.workflows.set(runId, new Workflow(this, runId, call));
  }
}
