// Report a dynamic workflow (the `Workflow` tool, used in ultracode) with its
// phases and agents.
//
// The SDK runs a workflow as a `local_workflow` task and streams its phases
// and agents as `workflow_progress`. Upstream reports tasks only to a client
// that declares `asyncTasks`, and drops `workflow_progress` for every client
// (measured 2026-12-26, SDK 0.3.257). Atelier does not declare `asyncTasks`:
// that would also change how background commands are reported.
//
// The patch: for a client without `asyncTasks`, `AsyncTaskRuntime` still
// tracks and reports workflows, and only workflows. Each progress update
// carries the phases and agents as `_meta["atelier.dev/workflow"]`. A message
// that has only the agents' tool call counts is merged into the last list.

function replaceAll(source, anchors, patch) {
  let code = source;
  for (const [name, [anchor, replacement, count = 1]] of Object.entries(anchors)) {
    if (source.split(anchor).length !== count + 1) {
      throw new Error(`Claude workflow anchors changed (${name}); audit the ${patch} patch`);
    }
    code = code.replaceAll(anchor, () => replacement);
  }
  return code;
}

/** Patches `src/async-tasks.ts`. */
export function patchClaudeWorkflowTasks(source) {
  const guard = '    if (!this.enabled) return;\n';
  const reports = '    if (!this.reports(message)) return;\n';
  const started = 'async taskStarted(message: AsyncTaskStarted): Promise<void> {\n';
  const backgrounded = 'async taskBackgrounded(message: AsyncTaskStarted): Promise<void> {\n';
  const progress = 'async taskProgress(message: TaskProgress): Promise<void> {\n';
  const updated = 'const patch = typeof taskOrId === "string" ? legacyPatch : taskOrId.patch;\n    if (!taskId || !patch) return;\n';
  const updatedHead = 'async taskUpdated(taskOrId: string | AsyncTaskUpdated, legacyPatch?: TaskPatch): Promise<void> {\n';
  const notified = 'if (!taskId || !state || state === "running" || state === "paused") return;\n';
  const notifiedHead = `${guard}    const message: AsyncTaskNotification =\n`;
  const level = `  ): Promise<void> {\n${guard}    const value = Array.isArray(tasksOrMessage)\n`;
  const known = '    if (!this.enabled && !this.tasks.has(taskId)) return;\n';
  return replaceAll(source, {
    type: ['  announced: boolean;\n', `  announced: boolean;
  /** A workflow's phases and agents, as last reported. */
  workflow?: Record<string, unknown>[];
`],
    message: ['type TaskProgress = TaskIdentity & {\n', `type TaskProgress = TaskIdentity & {
  workflow_progress?: unknown;
  workflow_agent_tool_calls?: unknown;
`],
    started: [started + guard, started + reports],
    backgrounded: [backgrounded + guard, backgrounded + reports],
    progress: [progress + guard, progress],
    updatedHead: [updatedHead + guard, updatedHead],
    updated: [updated, updated + known],
    notifiedHead: [notifiedHead, notifiedHead.slice(guard.length)],
    notified: [notified, notified + known],
    level: [level, level.replace(guard, '')],
    // This list comes before `task_started`, without the tool call. Only a
    // client with `asyncTasks` gets a task from it.
    levelTask: ['      live.add(taskId);\n', `      live.add(taskId);
      if (!this.enabled && !this.tasks.has(taskId)) continue;
`],
    publish: ['    const usage = taskUsage(message.usage);\n', `    const usage = taskUsage(message.usage);
    task.workflow = workflowProgress(task.workflow, message);
`],
    progressFields: ['      ...(usage ? { usage } : {}),\n', `      ...(usage ? { usage } : {}),
      ...(task.workflow ? { _meta: { "atelier.dev/workflow": task.workflow } } : {}),
`],
    progressType: ['      usage?: { totalTokens: number; toolUses: number; durationMs: number };\n', `      usage?: { totalTokens: number; toolUses: number; durationMs: number };
      _meta?: Record<string, unknown>;
`],
    // The end was already reported; the output file's path is for that panel.
    late: ['      !correctsLevelState &&\n      task.announced &&\n', `      this.enabled &&
      !correctsLevelState &&
      task.announced &&
`],
    lookup: ['  private task(taskId: string): AsyncTask {\n', `  /** A client without \`asyncTasks\` is told only about workflows. */
  private reports(message: AsyncTaskStarted): boolean {
    return this.enabled || field(message, "taskType", "task_type") === "local_workflow";
  }

  private task(taskId: string): AsyncTask {
`],
    helper: ['function taskIdOf(value: TaskIdentity): string | undefined {\n', `/** The phases and agents after a message: a full list replaces the last one. */
function workflowProgress(
  last: Record<string, unknown>[] | undefined,
  message: TaskProgress,
): Record<string, unknown>[] | undefined {
  if (Array.isArray(message.workflow_progress)) return message.workflow_progress.filter(isRecord);
  if (!last || !Array.isArray(message.workflow_agent_tool_calls)) return last;
  const calls = new Map(
    message.workflow_agent_tool_calls.filter(isRecord).map((agent) => [agent.index, agent.toolCalls]),
  );
  return last.map((entry) =>
    entry.type === "workflow_agent" && calls.has(entry.index)
      ? { ...entry, toolCalls: calls.get(entry.index) }
      : entry,
  );
}

function taskIdOf(value: TaskIdentity): string | undefined {
`],
  }, 'workflow task');
}

/** Patches the message loop in `src/acp-agent.ts`. */
export function patchClaudeWorkflowMessages(source) {
  const usage = `                  last_tool_name: message.last_tool_name,
                  usage: message.usage,
`;
  return replaceAll(source, {
    progress: [usage, `${usage}                  // The SDK streams these but leaves them out of its types.
                  ...workflowFields(message),
`],
  }, 'workflow message') + `
function workflowFields(message: object): {
  workflow_progress?: unknown;
  workflow_agent_tool_calls?: unknown;
} {
  const { workflow_progress, workflow_agent_tool_calls } = message as Record<string, unknown>;
  return { workflow_progress, workflow_agent_tool_calls };
}
`;
}
