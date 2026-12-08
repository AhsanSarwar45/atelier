// Show a subagent that the main agent restarts with `SendMessage`.
//
// The SDK restarts a finished background subagent when the main agent sends
// it a message. Its `task_started` names the `SendMessage` call, not an Agent
// call, and the subagent's messages still carry the FIRST Agent call's id
// (measured 2026-12-04, SDK 0.3.257). Upstream announces a child only once an
// Agent/Task call is known, and drops messages for a child that already
// finished, so the whole second run never reached the chat.
//
// The patch: a `SendMessage` call seen on the stream is remembered. A
// `task_started` for it announces the subagent again at once, under its own
// task id (not a `:generation:N` id), marked `atelier.dev/resumed` so the
// chat reopens the row it already has. The first Agent call's id is pointed
// at the new child: known when this process saw the first run, and otherwise
// taken by the one subagent being restarted, when there is exactly one.
export function patchClaudeResumedSubagents(source) {
  const anchors = {
    field: '  private readonly taskFinishPromises = new Map<string, Promise<void>>();',
    route: `    if (this.enabled && claudeMeta?.parentToolUseId) {
      const child = this.childByParentToolUse.get(claudeMeta.parentToolUseId);`,
    forced: '    if (forcedSessionId) return { ...notification, sessionId: forcedSessionId };',
    started: `  async taskStarted(task: TaskStarted, deliver: Publish): Promise<void> {
    if (!this.enabled) return;
    if (!task.subagentType) {
      if (task.toolUseId) {
        this.takePending(task.toolUseId);
        this.cleanupControl(task.toolUseId);
      }
      return;
    }
    const previous = this.children.get(task.taskId);
    if (previous && previous.terminalState === undefined) return;
`,
    session: '      sessionId: this.nextChildSessionId(task.taskId, previous),',
    announce: `    if (knownParentSessionId || !task.toolUseId) {`,
    type: '  announced?: boolean;',
    spawned: `        subagentSessionId: child.sessionId,
        name: child.name,
        task: child.task,
        capabilities: {},
      },`,
  };
  for (const [name, anchor] of Object.entries(anchors)) {
    if (source.split(anchor).length !== 2) {
      throw new Error(`Claude resumed-subagent anchors changed (${name}); audit the resumed-subagent patch`);
    }
  }
  let code = source;
  code = code.replace(anchors.type, `${anchors.type}
  /** Restarted by \`SendMessage\` after it had finished. */
  resumed?: boolean;`);
  code = code.replace(anchors.field, `${anchors.field}
  /** \`SendMessage\` calls seen on the stream, with the session that made them. */
  private readonly resumeCalls = new Map<string, string>();
  /** Restarted children whose first Agent call this process never saw. */
  private readonly unclaimedResumes: NativeSubagent[] = [];`);
  code = code.replace(anchors.forced, `    {
      const meta = update._meta?.claudeCode as { toolName?: string } | undefined;
      if (this.enabled && update.sessionUpdate === "tool_call" && meta?.toolName === "SendMessage") {
        this.resumeCalls.set(update.toolCallId, notification.sessionId);
      }
    }
${anchors.forced}`);
  code = code.replace(anchors.route, `    if (this.enabled && claudeMeta?.parentToolUseId) {
      const known = this.childByParentToolUse.get(claudeMeta.parentToolUseId);
      if (!known && this.unclaimedResumes.length === 1) {
        const claimed = this.unclaimedResumes.shift()!;
        this.childByParentToolUse.set(claudeMeta.parentToolUseId, claimed);
        for (const pending of this.takePending(claudeMeta.parentToolUseId)) await deliver(pending);
      }
      const child = this.childByParentToolUse.get(claudeMeta.parentToolUseId);`);
  code = code.replace(anchors.started, `${anchors.started}    const resumedBy = task.toolUseId ? this.resumeCalls.get(task.toolUseId) : undefined;
    if (task.toolUseId) this.resumeCalls.delete(task.toolUseId);
`);
  code = code.replace(anchors.session, `      sessionId: resumedBy !== undefined ? task.taskId : this.nextChildSessionId(task.taskId, previous),
      ...(resumedBy !== undefined ? { resumed: true } : {}),`);
  code = code.replace(anchors.announce, `    if (resumedBy !== undefined) {
      child.parentSessionId = previous?.parentSessionId ?? resumedBy;
      // Its messages still carry the first Agent call's id.
      if (previous?.parentToolUseId) this.childByParentToolUse.set(previous.parentToolUseId, child);
      else this.unclaimedResumes.push(child);
      await announceNativeSubagent(child, this.publish);
      return;
    }
${anchors.announce}`);
  code = code.replace(anchors.spawned, `        subagentSessionId: child.sessionId,
        name: child.name,
        task: child.task,
        capabilities: {},
        ...(child.resumed ? { _meta: { "atelier.dev/resumed": true } } : {}),
      },`);
  return code;
}
