// What one agent does, as Atelier shows it: the chat's main agent, or a
// subagent of it.

import { randomUUID } from 'node:crypto';

import { shown } from './content.mjs';
import { words } from './dsh.mjs';
import { checklist, COMMAND, described, diffs, HELPERS, input, PLAN, printed, title, TODO, tool, wentWrong, WORKFLOW } from './tools.mjs';
import { added, NO_USAGE } from './usage.mjs';
import { Workflow } from './workflow.mjs';

/** The most of a command's output that is sent. The end of it matters most. */
const OUTPUT = 200_000;
/** How often a running command's output is sent, in milliseconds. */
const PACE = 200;

export class Thread {
  constructor(chat, id, parent) {
    this.chat = chat;
    this.id = id;
    this.parent = parent;
    /** Calls under way, by id. */
    this.calls = new Map();
    /** Attempts whose text was sent as it came. dsh counts them anew when a conversation is opened again. */
    this.streamed = new Map();
    this.usage = NO_USAGE;
    /** How many calls it made. */
    this.count = 0;
  }

  /** An agent of a workflow is shown by the workflow alone, and so is all that is under it. */
  get hidden() {
    return this.concealed || Boolean(this.parent?.hidden);
  }

  /** The conversation that asks the user on this agent's behalf. */
  get asker() {
    return this.hidden ? this.chat.id : this.id;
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

  stream({ type, attemptId, chunk }) {
    if (type !== 'chunk' || !chunk.text) return;
    const thought = chunk.type === 'reasoning-delta';
    if (!thought && chunk.type !== 'text-delta') return;
    if (!this.streamed.has(attemptId)) this.streamed.set(attemptId, randomUUID());
    const messageId = `${this.streamed.get(attemptId)}:${chunk.index}`;
    this.say(thought ? 'agent_thought_chunk' : 'agent_message_chunk', messageId, chunk.text);
  }

  event({ type, data }) {
    switch (type) {
      case 'assistant/message':
        this.answered(data);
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
    if (!this.streamed.size) {
      message.content.forEach((block, at) => {
        if (!block.text) return;
        if (block.type === 'text') this.say('agent_message_chunk', `${message.id}:${at}`, block.text);
        if (block.type === 'reasoning') this.say('agent_thought_chunk', `${message.id}:${at}`, block.text);
      });
    }
    this.streamed.clear();
    const text = message.content.filter((block) => block.type === 'text').map((block) => block.text);
    if (text.length) this.said = text.join('\n');
    if (usage) this.uses(usage);
  }

  called({ callId, name, arguments: given }) {
    const call = { id: callId, name, input: input(given), output: '', read: 0 };
    this.calls.set(callId, call);
    this.count += 1;
    this.doing = title(call);
    if (name !== TODO && name !== PLAN && !HELPERS.includes(name)) this.start(call);
  }

  start(call) {
    this.send({
      sessionUpdate: 'tool_call',
      ...described(call),
      status: 'in_progress',
      _meta: {
        atelier: tool(call),
        ...(call.name === COMMAND ? { terminal_info: { terminal_id: call.id } } : {}),
      },
    });
  }

  /** A call became a job, which prints while it runs. */
  running({ jobId, toolCall }) {
    const call = toolCall && this.calls.get(toolCall.callId);
    if (call?.name === COMMAND) this.chat.jobs.set(jobId, { call, thread: this });
  }

  /** The output of a running command so far, at most every `PACE`. */
  prints(call) {
    call.due ??= setTimeout(() => {
      call.due = undefined;
      this.send({
        sessionUpdate: 'tool_call_update',
        toolCallId: call.id,
        _meta: { terminal_output: { terminal_id: call.id, data: call.output.slice(-OUTPUT) } },
      });
    }, PACE);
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
    const failed = Boolean(message.isError) || wentWrong(call.value);
    if (call.name === PLAN) return;
    if (call.name === TODO) {
      if (!failed) this.send({ sessionUpdate: 'plan', entries: checklist(call.input) });
      return;
    }
    if (HELPERS.includes(call.name)) {
      if (!failed) return;
      this.start(call);
    }
    if (error?.code === 'SANDBOX_UNAVAILABLE') this.chat.noSandbox();
    this.send(async () => ({
      sessionUpdate: 'tool_call_update',
      toolCallId: call.id,
      status: failed ? 'failed' : 'completed',
      content: [...diffs(meta), ...(await shown(this.chat.ctx, message.content).catch((why) => [
        { type: 'content', content: { type: 'text', text: words(why) } },
      ]))],
      ...(call.name === COMMAND ? { _meta: this.ended(call) } : {}),
    }));
    if (call.name === COMMAND && call.value?.jobId) this.chat.leftRunning(call);
  }

  ended({ id, value, output }) {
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
