// Answer what fills the context window now, and stop or park one subagent.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchSessionControls(source) {
  const agent = join(source, 'src', 'acp-agent.ts');
  let code = readFileSync(agent, 'utf8');
  const methodAnchor = '  async newSession(params: NewSessionRequest): Promise<NewSessionResponse> {';
  if (code.split(methodAnchor).length - 1 !== 1) {
    throw new Error('claude-agent-acp session method shape changed; audit the context-window patch');
  }
  const method = `  async atelierWindowNow(params: { sessionId: string }) {
    const session = this.sessions[params.sessionId];
    if (!session) {
      throw RequestError.invalidParams({ sessionId: params.sessionId }, "Unknown session");
    }
    return session.query.getContextUsage();
  }

  async atelierSubagentControl(params: { sessionId: string; agentId: string; action: "stop" | "park" }) {
    const session = this.sessions[params.sessionId];
    if (!session) {
      throw RequestError.invalidParams({ sessionId: params.sessionId }, "Unknown session");
    }
    if (params.action === "stop") {
      if (session.asyncTaskRuntime?.canStop(params.agentId)) {
        const stopped = await this.stopAsyncTask({
          sessionId: params.sessionId,
          asyncTaskId: params.agentId,
        });
        return { ok: stopped.stopped };
      }
      await session.query.stopTask(params.agentId);
      return { ok: true };
    }
    const call = session.liveBackgroundTasks.get(params.agentId)?.parentToolUseId;
    if (!call) return { ok: true, parked: false };
    return { ok: true, parked: (await session.query.backgroundTasks(call)) ?? false };
  }

${methodAnchor}`;
  code = code.replace(methodAnchor, method);

  const routeAnchor = '    .onRequest(methods.agent.session.new, (ctx) => agent.newSession(ctx.params))';
  if (code.split(routeAnchor).length - 1 !== 1) {
    throw new Error('claude-agent-acp router shape changed; audit the context-window patch');
  }
  const route = `    .onRequest(
      "_atelier/session/context-breakdown",
      {
        parse: (raw: unknown) => {
          const value = raw as { sessionId?: unknown } | null;
          if (typeof value?.sessionId !== "string" || value.sessionId.length === 0) {
            throw RequestError.invalidParams(raw, "sessionId is required");
          }
          return { sessionId: value.sessionId };
        },
      },
      (ctx) => agent.atelierWindowNow(ctx.params),
    )
    .onRequest(
      "_atelier/session/subagent-control",
      {
        parse: (raw: unknown) => {
          const value = raw as { sessionId?: unknown; agentId?: unknown; action?: unknown } | null;
          if (typeof value?.sessionId !== "string" || value.sessionId.length === 0 ||
              typeof value.agentId !== "string" || value.agentId.length === 0 ||
              (value.action !== "stop" && value.action !== "park")) {
            throw RequestError.invalidParams(raw, "sessionId, agentId, and a valid action are required");
          }
          return {
            sessionId: value.sessionId,
            agentId: value.agentId,
            action: value.action as "stop" | "park",
          };
        },
      },
      (ctx) => agent.atelierSubagentControl(ctx.params),
    )
${routeAnchor}`;
  code = code.replace(routeAnchor, route);
  const steeringMeta = `        steering: {
          supported: true,
        },`;
  if (code.split(steeringMeta).length - 1 !== 1) {
    throw new Error('claude-agent-acp initialize metadata changed; audit the subagent-control patch');
  }
  code = code.replace(steeringMeta, `${steeringMeta}
        atelier: {
          subagentControls: ["stop", "park", "say"],
        },`);
  writeFileSync(agent, code);
}
