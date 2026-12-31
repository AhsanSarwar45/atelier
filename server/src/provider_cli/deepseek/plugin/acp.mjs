// Atelier's chats, over the Agent Client Protocol on stdin and stdout.

import { randomUUID } from 'node:crypto';

import { mcpTool, permission, questions } from './asks.mjs';
import { Chat } from './chat.mjs';
import { report, wait } from './dsh.mjs';
import { usualAccess } from './files.mjs';
import { FIRST, signedIn } from './models.mjs';
import { INVALID, listen, NO_METHOD, NOT_FOUND, Refused } from './rpc.mjs';

/** Its place among the parts of the system prompt: after dsh's own. */
const GUIDANCE_ORDER = 9950;
/** How long closing waits for a chat that does not stop. */
const PATIENCE = 5000;

const ABOUT = {
  protocolVersion: 1,
  agentInfo: { name: 'deepseek-harness', version: '1' },
  agentCapabilities: {
    loadSession: false,
    promptCapabilities: { image: true, audio: false, embeddedContext: true },
    mcpCapabilities: { http: true, sse: false },
    sessionCapabilities: { close: {}, resume: {}, fork: {} },
  },
  authMethods: [],
  // Each command is a session of its own. Closing the chat ends them.
  _meta: { atelier: { subagentControls: ['stop', 'say'], commandsOutliveAgent: true } },
};

const gone = (id) => new Refused(NOT_FOUND, `The session ${id} was not found.`);

export async function chats(ctx) {
  const open = new Map();
  const guidance = new Map();
  usualAccess(ctx.fs);

  const chatOf = (id) => {
    const chat = open.get(id);
    if (!chat) throw gone(id);
    return chat;
  };

  /** The chat and the thread of an agent's conversation. A subagent's is new when it first says something. */
  const found = ({ header: { id, parentSession, origin } }, session) => {
    for (const chat of open.values()) {
      const thread = chat.threads.get(id);
      if (thread) return { chat, thread };
      const parent = origin === 'subagent' && chat.threads.get(parentSession);
      if (parent) return { chat, thread: chat.child(session, parent) };
    }
    return undefined;
  };
  const at = (session) => found(session, session);

  const on = (event, tell) =>
    ctx.on(event, (...told) => {
      try {
        tell(...told);
      } catch (error) {
        report(error);
      }
    });

  ctx.systemPrompt.section({
    name: 'atelier:guidance',
    order: GUIDANCE_ORDER,
    interpolate: false,
    text: ({ agent, session }) => guidance.get((agent?.session ?? session)?.id) ?? '',
  });

  on('session/event', (session, event) => {
    const one = at(session);
    one?.chat.event(one.thread, event);
  });
  on('agent/created', ({ agent }) => {
    const one = at(agent.session);
    if (!one) return;
    one.thread.agent = agent;
    if (one.thread !== one.chat.main) one.chat.shareTools(agent);
  });
  const each = (then) => () => {
    for (const chat of open.values()) then(chat);
  };
  on('tools/change', each((chat) => chat.toolsChanged()));
  on('skills/change', each((chat) => chat.agent && chat.tellCommands()));
  on('agent/assistant-stream', ({ agent, frame }) => at(agent.session)?.thread.stream(frame));
  on('tools/result', (call, result) => call.agent && at(call.agent.session)?.thread.result(call, result));
  ctx.on('tools/pre-execute', async (exec, next) => {
    const decision = await next();
    const one = exec.agent && at(exec.agent.session);
    return one && decision.kind === 'allow' ? mcpTool(one.chat, one.thread, exec) : decision;
  });
  ctx.on('tools/execute', (exec, next) => {
    const one = exec.agent && at(exec.agent.session);
    return one ? one.thread.runs(exec, next) : next();
  });
  on('agent/status', ({ agent, status }) => open.get(agent.session.id)?.status(status));
  on('agent/inbox/claimed', ({ agent, message, turn }) => open.get(agent.session.id)?.claimed({ message, turn }));
  on('agent/error', ({ agent, turn, error }) => {
    const one = at(agent.session);
    if (one?.thread === one?.chat.main) one?.chat.fails(turn, error.failure ?? error);
    else if (one) one.thread.failure = error.message;
  });
  const helper = (then) => (run) => {
    for (const chat of open.values()) if (chat.threads.has(run.parentSessionId)) then(chat, run);
  };
  on('subagent/start', helper((chat, run) => chat.helperStarts(run)));
  on('subagent/end', helper((chat, run) => chat.helperEnds(run)));
  const workflow = (then) => ({ id }, told) => {
    for (const chat of open.values()) if (chat.workflows.has(id)) then(chat.workflows.get(id), told);
  };
  on('workflow/phase', workflow((run, title) => run.phase(title)));
  on('workflow/agent-start', workflow((run, agent) => run.started(agent)));
  on('workflow/agent-end', workflow((run, agent) => run.finished(agent)));
  on('workflow/end', workflow((run, end) => run.ended(end)));
  ctx.jobs.events.subscribe({ owners: 'all' }, (event) => {
    for (const chat of open.values()) chat.job(event);
  });
  ctx.on('approval/request', (request, next) => {
    const one = at(request.agent.session);
    return one ? permission(one.chat, one.thread, request) : next();
  });
  ctx.on('user-questions/request', (request, next) => {
    const one = request.agent && at(request.agent.session);
    return one ? questions(one.chat, one.thread, request) : next();
  });

  /** Open a chat with one of dsh's ways to start an agent. */
  async function started(id, { cwd, mcpServers, _meta }, make) {
    const folder = ctx.fs.processPath(await ctx.fs.resolve(cwd));
    const chat = new Chat({ ctx, line }, id, folder);
    guidance.set(id, _meta?.deepseek?.systemPrompt?.append ?? '');
    open.set(id, chat);
    try {
      const agentOptions = { provider: await signedIn(ctx), model: FIRST };
      const leaveOut = _meta?.deepseek?.mcp?.leaveOut ?? [];
      await chat.open(mcpServers ?? [], leaveOut, (setup) => make({ agentOptions, setup }, folder));
    } catch (error) {
      forget(id);
      throw error;
    }
    setTimeout(() => {
      chat.tellCommands();
      chat.tellMissing();
    }, 0);
    return chat;
  }

  function forget(id) {
    open.delete(id);
    guidance.delete(id);
  }

  async function close(id) {
    const chat = open.get(id);
    if (!chat) return;
    try {
      await Promise.race([chat.close(), wait(PATIENCE)]);
    } finally {
      forget(id);
    }
  }

  async function header(id) {
    const known = (await ctx.sessionPersistence.stat(id))?.header;
    if (!known || known.origin === 'subagent') throw gone(id);
    return known;
  }

  /** A new conversation with everything up to the last turn that ended. */
  async function fork({ sessionId, cwd }) {
    await header(sessionId);
    const source = await ctx.sessionQuery.observeSession(sessionId);
    try {
      const last = source.events.findLast(({ type }) => type === 'turn/end');
      if (!last) throw new Refused(INVALID, 'The chat has no finished answer to fork from.');
      const child = await source.data.fork(randomUUID(), { at: last.seq, meta: {} });
      const chat = await started(child.header.id, { cwd }, (options) =>
        ctx.agents.createFromData(child, { mode: 'create', ...options })
      );
      await close(chat.id);
      return { sessionId: chat.id };
    } finally {
      source[Symbol.dispose]();
    }
  }

  const answers = {
    initialize: () => ABOUT,
    'session/new': async (params) => {
      const sessionId = randomUUID();
      const chat = await started(sessionId, params, (options, cwd) =>
        ctx.agents.create({ sessionId, meta: { cwd }, ...options })
      );
      return chat.state();
    },
    'session/resume': async (params) => {
      const { sessionId } = params;
      await header(sessionId);
      const chat = await started(sessionId, params, (options) =>
        ctx.agents.resume({ resumeSessionId: sessionId, ...options })
      );
      return chat.state();
    },
    'session/fork': fork,
    'session/close': ({ sessionId }) => close(sessionId),
    'session/prompt': ({ sessionId, prompt }) => chatOf(sessionId).prompt(prompt),
    'session/set_mode': ({ sessionId, modeId }) => chatOf(sessionId).setMode(modeId),
    'session/set_config_option': ({ sessionId, configId, value }) => chatOf(sessionId).setOption(configId, value),
    '_atelier/session/steer': ({ sessionId, prompt }) => chatOf(sessionId).steer(prompt),
    '_atelier/session/stop-all': ({ sessionId }) => chatOf(sessionId).stopAll(),
    '_atelier/session/stop-main': ({ sessionId }) => chatOf(sessionId).stopMain(),
    '_atelier/session/subagent-control': ({ sessionId, agentId }) => chatOf(sessionId).stopHelper(agentId),
    '_atelier/session/context-breakdown': ({ sessionId }) => chatOf(sessionId).breakdown(),
  };

  const line = listen({
    answer(method, params) {
      if (!Object.hasOwn(answers, method)) throw new Refused(NO_METHOD, `${method} is not a request this agent knows.`);
      return answers[method](params);
    },
    told(method, { sessionId }) {
      if (method === 'session/cancel') void open.get(sessionId)?.cancel();
    },
  });
  await line.ended;
  await Promise.all([...open.keys()].map(close));
}
