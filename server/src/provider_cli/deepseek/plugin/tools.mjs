// How a tool call of DeepSeek Harness looks in Atelier's protocol.

import { target } from './mcp.mjs';

const KINDS = {
  read: 'read',
  read_image: 'read',
  edit: 'edit',
  write: 'edit',
  apply_patch: 'edit',
  bash: 'execute',
  pwsh: 'execute',
  glob: 'search',
  grep: 'search',
  web_fetch: 'fetch',
  web_search: 'fetch',
  exit_plan_mode: 'switch_mode',
};

/** The one argument that says most about a call. */
const SAYS = ['description', 'file_path', 'path', 'pattern', 'url', 'name', 'skill', 'id'];

/** Calls Atelier shows as something other than a row of their own. */
export const TODO = 'todo_write';
export const PLAN = 'exit_plan_mode';
export const HELPERS = ['subagent', 'subagent_fork'];
export const WORKFLOW = 'workflow';

/** A command in the shell: dsh has PowerShell on Windows, and Bash elsewhere. */
export const isCommand = ({ name }) => name === 'bash' || name === 'pwsh';

/** What a command does, in the model's words where it has said so. */
export const purpose = ({ description, command }) => description?.trim?.() || command;

/** What a command may do in dsh's sandbox, from least to most. */
export const WIDTH = ['read-only', 'workspace-write', 'danger-full-access'];

export function input(text) {
  try {
    const read = JSON.parse(text || '{}');
    return read && typeof read === 'object' ? read : { value: read };
  } catch {
    return { value: text };
  }
}

export function title({ name, input: given }) {
  const said = given.command ?? given.queries?.join(', ') ?? SAYS.map((key) => given[key]).find((one) => typeof one === 'string');
  return said ? `${name}: ${said}` : name;
}

/** The tool of a call, which `calls.rs` gives Atelier's name. */
export const tool = ({ name }) => ({ tool: name, mcp: target(name) });

/** The call as a permission request and the start of a row both show it. */
export function described(call) {
  const path = call.input.file_path ?? call.input.path;
  return {
    toolCallId: call.id,
    title: title(call),
    kind: KINDS[call.name] ?? 'other',
    rawInput: call.input,
    ...(typeof path === 'string' ? { locations: [{ path }] } : {}),
  };
}

export const diffs = (meta) =>
  (meta?.diffs ?? []).map(({ path, oldText, newText }) => ({ type: 'diff', path, oldText: oldText ?? null, newText }));

export const checklist = ({ todos }) =>
  (Array.isArray(todos) ? todos : []).map(({ content, status }) => ({ content, status, priority: 'medium' }));

/** A command that ended, but not well. dsh gives its output as an ordinary result. */
export const wentWrong = (value) =>
  value?.kind === 'foreground' && Boolean(value.exitCode || value.signal || value.timedOut || value.aborted);

/** What a command printed, from its result. */
export const printed = (value) => [value?.stdout?.text, value?.stderr?.text].filter(Boolean).join('\n');
