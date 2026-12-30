// One prompt with no chat, for `once.rs`: a JSON request on stdin, and lines
// of JSON on stdout. Its MCP server is written as in the Agent Client Protocol.

import { randomUUID } from 'node:crypto';
import { text as whole } from 'node:stream/consumers';

import { heard } from './content.mjs';
import { coded, createUserMessage, installModelSelection, ready, wait } from './dsh.mjs';
import { connect } from './mcp.mjs';
import { expired, KEY, route, unreadable } from './models.mjs';
import { INVALID, Refused } from './rpc.mjs';
import { input } from './tools.mjs';
import { added, NO_USAGE } from './usage.mjs';

const WEB = ['web_search', 'web_fetch'];

const say = (line) => process.stdout.write(`${JSON.stringify(line)}\n`);
const failed = (error) => say({ failed: coded(error) });

/** How long to wait before a failed request is sent again, or undefined when it is not. dsh does this only for an agent. */
function pause({ initialDelayMs, maxDelayMs, maxRetries = 5, retryableCodes }, { code, providerRetryAfterMs: asked = 0 }, sent) {
  if (sent > maxRetries || asked > maxDelayMs || (retryableCodes && !retryableCodes.includes(code))) return undefined;
  return asked || Math.min(initialDelayMs * 2 ** (sent - 1), maxDelayMs);
}

/** With no tools there is nothing to run, so the model is asked directly, without dsh's own long prompt. */
async function plain(ctx, { system }, choice, content) {
  const messages = [createUserMessage({ content, source: { kind: 'user' } })];
  const policy = ctx.llm.providerRetryPolicy(choice.provider);
  for (let sent = 1; ; sent += 1) {
    let text = '';
    let usage = NO_USAGE;
    let failure;
    for await (const chunk of ctx.llm.stream({ ...choice, ...(system ? { system } : {}), messages })) {
      if (chunk.type === 'text-delta') text += chunk.text;
      if (chunk.type === 'usage') usage = added(NO_USAGE, chunk.usage);
      if (chunk.type === 'finish') failure = chunk.reason.failure;
    }
    if (!failure) {
      say({ text });
      return say({ usage, model: choice.model });
    }
    const delay = pause(policy, failure, sent);
    if (delay === undefined) return failed(failure);
    await wait(delay);
  }
}

async function withTools(ctx, { system, server, folder }, choice, content) {
  if (system) {
    ctx.systemPrompt.section({ name: 'atelier:once', order: 9950, interpolate: false, text: () => system });
  }
  let usage = NO_USAGE;
  let reason;
  let last = '';
  ctx.on('session/event', (_, { type, data }) => {
    if (type === 'assistant/message') {
      if (data.usage) usage = added(usage, data.usage);
      last = data.message.content.filter((block) => block.type === 'text').map((block) => block.text).join('\n');
    }
    if (type === 'tool/call' && data.name === 'web_fetch') say({ opened: input(data.arguments).url });
    if (type === 'tool/result') for (const { title, url } of data.meta?.sources ?? []) say({ found: { title, url } });
    if (type === 'turn/end') reason = data.reason;
  });
  const { agent } = await ready(() =>
    ctx.agents.create({
      sessionId: randomUUID(),
      meta: { cwd: folder },
      agentOptions: choice,
      async setup(agentCtx) {
        installModelSelection(agentCtx);
        agentCtx.tools.restrict({ allow: server ? [] : WEB });
        if (server) await connect(agentCtx, folder, [server], []);
      },
    })
  );
  agent.followup(createUserMessage({ content, source: { kind: 'user' } }));
  await agent.whenIdle();
  const error = reason?.error ?? (await expired(ctx, reason?.kind));
  if (error) return failed(error);
  say({ text: last });
  return say({ usage, model: choice.model });
}

export async function answerOnce(ctx) {
  const request = JSON.parse(await whole(process.stdin));
  const { model, effort, prompt, images = [] } = request;
  const choice = { provider: (await route(ctx)) ?? KEY, model, ...(effort ? { reasoningEffort: effort } : {}) };
  try {
    const content = await ready(() => heard(ctx, [{ type: 'text', text: prompt }, ...images.map((image) => ({ type: 'image', ...image }))]));
    const why = await unreadable(ctx, choice, content);
    if (why) throw new Refused(INVALID, why);
    await (request.web || request.server ? withTools : plain)(ctx, request, choice, content);
  } catch (error) {
    failed(error);
  }
}
