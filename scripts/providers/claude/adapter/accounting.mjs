// Report what a subagent spent: seconds, tokens and tool calls.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchAccounting(source) {
  const types = join(source, 'src', 'acp-subagents.ts');
  let code = readFileSync(types, 'utf8');
  const stateType = `export type SubagentStateUpdate = {
  sessionUpdate: "subagent_state_update";
  subagentSessionId: string;
  state: SubagentState;
  _meta?: Record<string, unknown> | null;
};`;
  if (code.split(stateType).length - 1 !== 1) {
    throw new Error('claude-acp subagent update union changed; audit child accounting parity');
  }
  code = code.replace(stateType, `${stateType}

export type SubagentUsageUpdate = {
  sessionUpdate: "subagent_usage_update";
  subagentSessionId: string;
  usage: {
    seconds: number;
    tokens: number;
    calls: number;
    includedInPromptUsage: true;
  };
  _meta?: Record<string, unknown> | null;
};`);
  const union = `  | SubagentStateUpdate
  | AsyncTaskSpawnedUpdate`;
  if (code.split(union).length - 1 !== 1) {
    throw new Error('claude-acp session update members changed; audit child accounting parity');
  }
  code = code.replace(union, `  | SubagentStateUpdate
  | SubagentUsageUpdate
  | AsyncTaskSpawnedUpdate`);
  writeFileSync(types, code);

  const native = join(source, 'src', 'native-subagents.ts');
  code = readFileSync(native, 'utf8');
  const finishAnchor = `  async finishTask(`;
  if (code.split(finishAnchor).length - 1 !== 1) {
    throw new Error('claude-acp native child runtime changed; audit child accounting parity');
  }
  code = code.replace(finishAnchor, `  async toolUsage(
    toolUseId: string,
    usage: { seconds: number; tokens: number; calls: number },
  ): Promise<void> {
    if (!this.enabled) return;
    const child = this.childByParentToolUse.get(toolUseId);
    if (!child) return;
    await announceNativeSubagent(child, this.publish);
    await this.publish({
      sessionId: child.parentSessionId,
      update: {
        sessionUpdate: "subagent_usage_update",
        subagentSessionId: child.sessionId,
        usage: { ...usage, includedInPromptUsage: true },
      },
    });
  }

${finishAnchor}`);
  const childAnchor = `      const child = this.childByParentToolUse.get(toolCallId);
      if (child && !child.announced) {`;
  if (code.split(childAnchor).length - 1 !== 1) {
    throw new Error('claude-acp native child routing changed; audit child accounting parity');
  }
  code = code.replace(childAnchor, `      const child = this.childByParentToolUse.get(toolCallId);
      const atelierUsage = update._meta?.["atelier.dev/usage"] as
        { seconds: number; tokens: number; calls: number } | undefined;
      if (child && atelierUsage) await this.toolUsage(toolCallId, atelierUsage);
      if (child && !child.announced) {`);
  writeFileSync(native, code);

  const agent = join(source, 'src', 'acp-agent.ts');
  code = readFileSync(agent, 'utf8');
  const metaType = `export type ToolUpdateMeta = {
  claudeCode?: {`;
  if (code.split(metaType).length - 1 !== 1) {
    throw new Error('claude-acp tool metadata shape changed; audit child accounting parity');
  }
  code = code.replace(metaType, `export type ToolUpdateMeta = {
  "atelier.dev/usage"?: {
    seconds: number; tokens: number; calls: number; includedInPromptUsage: true;
  };
  claudeCode?: {`);

  const resultAnchor = `          const { _meta: toolMeta, ...toolUpdate } = toolUpdateFromToolResult(
            chunk,
            toolUseCache[chunk.tool_use_id],
            supportsTerminalOutput,
            toolUseResult,
          );`;
  if (code.split(resultAnchor).length - 1 !== 1) {
    throw new Error('claude-acp tool result shape changed; audit child accounting parity');
  }
  code = code.replace(resultAnchor, `${resultAnchor}
          const atelierAgentUsage =
            (toolUse.name === "Agent" || toolUse.name === "Task") &&
            toolUseResult !== null && typeof toolUseResult === "object"
              ? toolUseResult as { totalDurationMs?: unknown; totalTokens?: unknown; totalToolUseCount?: unknown }
              : null;
          const atelierAgentSpent = atelierAgentUsage
            ? Number(atelierAgentUsage.totalDurationMs ?? 0) +
              Number(atelierAgentUsage.totalTokens ?? 0) +
              Number(atelierAgentUsage.totalToolUseCount ?? 0)
            : 0;`);

  const metaResult = `              claudeCode: {
                toolName: toolUse.name,
                ...(nonExecution ?? {}),
              },
              ...(toolMeta?.terminal_exit ? { terminal_exit: toolMeta.terminal_exit } : {}),`;
  if (code.split(metaResult).length - 1 !== 1) {
    throw new Error('claude-acp completed tool metadata changed; audit child accounting parity');
  }
  code = code.replace(metaResult, `              claudeCode: {
                toolName: toolUse.name,
                ...(nonExecution ?? {}),
              },
              ...(atelierAgentUsage && atelierAgentSpent > 0 ? {
                "atelier.dev/usage": {
                  seconds: Math.round(Number(atelierAgentUsage.totalDurationMs ?? 0) / 1000),
                  tokens: Number(atelierAgentUsage.totalTokens ?? 0),
                  calls: Number(atelierAgentUsage.totalToolUseCount ?? 0),
                  includedInPromptUsage: true,
                },
              } : {}),
              ...(toolMeta?.terminal_exit ? { terminal_exit: toolMeta.terminal_exit } : {}),`);
  writeFileSync(agent, code);
}
