// What the user is asked: permissions, a plan's approval, and questions. dsh
// refuses what a subagent asks for itself, and never asks about an MCP tool, so
// Atelier does that for every agent.

import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { kept, UserQuestionError } from './dsh.mjs';
import { isUsers, target } from './mcp.mjs';
import { placed } from './thread.mjs';
import { described, isCommand, PLAN, tool, WIDTH } from './tools.mjs';

const ALLOW = { optionId: 'allow', name: 'Allow once', kind: 'allow_once' };
const REJECT = { optionId: 'reject', name: 'Reject', kind: 'reject_once' };
const KEEP_PLANNING = 'Keep planning';
/** The mode without a sandbox. */
const FULL = 'danger-full-access';
/** How long a rejected plan waits for what the user wants changed, in milliseconds. */
const FEEDBACK = 3000;

/** What the user can always allow: an MCP tool, or this command, in this folder, with the access it asks for. */
function rule(chat, call) {
  if (!isCommand(call)) return target(call.name);
  const { command, workdir, sandbox_permissions: access } = call.input;
  const folder = resolve(chat.ctx.get('workingDirectory').get(chat.session), workdir ?? '');
  return { command, folder, access, inProject: folder === chat.cwd };
}

/** Whether a rule that `rules.rs` keeps allows it. One for more access allows less, too. */
async function always({ server, method, command, folder, access }) {
  try {
    const { allow } = JSON.parse(await readFile(kept('settings.json'), 'utf8'));
    if (server) return allow.mcp.includes(`${server}/${method}`);
    const enough = WIDTH.slice(WIDTH.indexOf(access));
    return enough.some((given) => allow[given]?.includes(`${folder}: ${command}`));
  } catch {
    return false;
  }
}

async function choose(chat, thread, call, options, signal) {
  await chat.told;
  const { id, place } = thread.visible;
  const asked = { sessionId: id, toolCall: placed(call, place), options };
  const answer = await chat.line.request('session/request_permission', asked, signal);
  return answer?.outcome?.outcome === 'selected' ? answer.outcome.optionId : undefined;
}

/** Why a call needs permission. dsh's own sentence names the access by its id. */
function why({ sandbox_permissions: access, justification }) {
  const named = { [FULL]: 'full access', 'workspace-write': 'workspace write' }[access];
  return named && justification && `Needs ${named}: ${justification}`;
}

/** dsh asks before a command or a write leaves the sandbox. */
export async function permission(chat, thread, { callId, toolName, input = {}, reason, displayReason, signal }) {
  const call = thread.calls.get(callId) ?? { id: callId ?? `approval-${Date.now()}`, name: toolName, input };
  const lasting = rule(chat, call);
  if (lasting && (await always(lasting))) return 'allowed-once';
  const atelier = { ...tool(call), reason: why(call.input) ?? displayReason?.en ?? reason, rule: lasting };
  const toolCall = { ...described(call), _meta: { atelier } };
  const chosen = await choose(chat, thread, toolCall, [ALLOW, REJECT], signal);
  if (chosen === undefined) return 'cancelled';
  return chosen === ALLOW.optionId ? 'allowed-once' : 'rejected';
}

/** A server runs outside the sandbox, so its tools need permission in every mode but full access. */
export async function mcpTool(chat, thread, { callId, name, arguments: input, signal }) {
  if (!isUsers(name) || chat.mode() === FULL) return { kind: 'allow' };
  const answer = await permission(chat, thread, { callId, toolName: name, input, signal });
  if (answer === 'cancelled') return { kind: 'cancel' };
  return answer === 'rejected' ? { kind: 'deny', reason: 'The user rejected this call.' } : { kind: 'allow' };
}

async function approval(chat, thread, question, signal) {
  const { approve, callId } = question.intent;
  const plan = question.detail;
  const toolCall = {
    toolCallId: callId,
    title: 'Plan',
    kind: 'switch_mode',
    rawInput: { plan },
    _meta: { atelier: { tool: PLAN, plan } },
  };
  const options = [{ ...ALLOW, name: approve }, { ...REJECT, name: KEEP_PLANNING }];
  return chat.reviewing(async (words) => {
    const chosen = await choose(chat, thread, toolCall, options, signal);
    if (chosen === undefined) throw new UserQuestionError('The plan was not reviewed.', 'ASK_CANCELLED');
    if (chosen === ALLOW.optionId) return { answers: [{ id: question.id, selected: [approve] }] };
    const custom = await words(FEEDBACK);
    return { answers: [{ id: question.id, selected: custom ? [] : [KEEP_PLANNING], ...(custom ? { custom } : {}) }] };
  });
}

const field = (at) => `question_${at}`;
const ownWords = (at) => `question_${at}_own_words`;

function form(questions) {
  const properties = {};
  questions.forEach(({ question, detail, header, options, multiSelect }, at) => {
    const about = { title: header ?? question, description: [question, detail].filter(Boolean).join('\n\n') };
    const choices = (options ?? []).map(({ label, description }) => ({ const: label, title: label, description }));
    if (!choices.length) {
      properties[field(at)] = { type: 'string', ...about };
      return;
    }
    properties[field(at)] = multiSelect
      ? { type: 'array', items: { type: 'string', oneOf: choices }, ...about }
      : { type: 'string', oneOf: choices, ...about };
    properties[ownWords(at)] = { type: 'string', title: 'Other', _meta: { atelier: { ownWordsFor: field(at) } } };
  });
  return { type: 'object', properties };
}

function answered({ id, options }, at, content) {
  const chosen = content[field(at)];
  const own = options?.length ? content[ownWords(at)] : chosen;
  if (own) return { id, selected: [], custom: String(own) };
  const selected = [chosen ?? []].flat();
  return selected.length ? { id, selected } : { id, selected: [], custom: 'The user did not answer this question.' };
}

export async function questions(chat, thread, request) {
  const { signal } = request;
  const [first] = request.questions;
  if (first.intent?.kind === 'plan-review') return approval(chat, thread, first, signal);
  await chat.told;
  const answer = await chat.line.request(
    'elicitation/create',
    {
      mode: 'form',
      sessionId: thread.id,
      elicitationId: request.wait?.callId ?? `question-${Date.now()}`,
      message: first.question,
      requestedSchema: form(request.questions),
    },
    signal
  );
  if (!answer || answer.action === 'cancel') throw new UserQuestionError('The questions were not answered.', 'ASK_CANCELLED');
  const content = answer.action === 'accept' ? (answer.content ?? {}) : {};
  return { answers: request.questions.map((question, at) => answered(question, at, content)) };
}
