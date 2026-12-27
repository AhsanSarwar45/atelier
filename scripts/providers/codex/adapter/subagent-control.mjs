// Stop one subagent's turn.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchSubagentControl(source) {
  const server = join(source, 'src', 'CodexAcpServer.ts');
  let code = readFileSync(server, 'utf8');
  const methodAnchor = '    async extMethod(method: string, params: Record<string, unknown>): Promise<Record<string, unknown>> {';
  if (code.split(methodAnchor).length - 1 !== 1) {
    throw new Error('codex-acp extension method shape changed; audit the subagent-control patch');
  }
  const method = `    async atelierSubagentControl(params: {sessionId: string; agentId: string; action: "stop"}) {
        const activeSession = this.sessions.get(params.sessionId);
        if (!activeSession) {
            throw RequestError.invalidParams(undefined, \`Unknown session: \${params.sessionId}\`);
        }
        const [root, child] = await this.runWithProcessCheck(() => Promise.all([
            this.codexAcpClient.readSessionThread(params.sessionId),
            this.codexAcpClient.readSessionThread(params.agentId),
        ]));
        if (child.sessionId !== root.sessionId) {
            throw RequestError.invalidParams(undefined, \`Codex agent \${params.agentId} does not belong to this session\`);
        }
        const active = [...child.turns].reverse().find(turn => turn.status === "inProgress");
        if (!active) {
            throw RequestError.invalidParams(undefined, \`Codex agent \${params.agentId} has no active turn to stop\`);
        }
        await this.runWithProcessCheck(() => this.codexAcpClient.turnInterrupt({
            threadId: params.agentId,
            turnId: active.id,
        }));
        return {ok: true};
    }

${methodAnchor}`;
  code = code.replace(methodAnchor, method);

  const steeringMeta = `                steering: {
                    supported: true,
                },`;
  if (code.split(steeringMeta).length - 1 !== 1) {
    throw new Error('codex-acp initialize metadata changed; audit the subagent-control patch');
  }
  code = code.replace(steeringMeta, `${steeringMeta}
                atelier: {
                    subagentControls: ["stop", "say"],
                },`);
  writeFileSync(server, code);

  const index = join(source, 'src', 'index.ts');
  code = readFileSync(index, 'utf8');
  const parserAnchor = `const sessionSteerParamsParser = z.object({`;
  if (code.split(parserAnchor).length - 1 !== 1) {
    throw new Error('codex-acp extension parser shape changed; audit the subagent-control patch');
  }
  code = code.replace(parserAnchor, `const atelierSubagentControlParamsParser = z.object({
    sessionId: z.string().min(1),
    agentId: z.string().min(1),
    action: z.literal("stop"),
});

${parserAnchor}`);
  const routeAnchor = `        .onRequest(SESSION_STEERING_METHOD, sessionSteerParamsParser, (ctx) => getAgent().extMethod(SESSION_STEERING_METHOD, ctx.params))`;
  if (code.split(routeAnchor).length - 1 !== 1) {
    throw new Error('codex-acp extension router shape changed; audit the subagent-control patch');
  }
  code = code.replace(routeAnchor, `        .onRequest("_atelier/session/subagent-control", atelierSubagentControlParamsParser, (ctx) => getAgent().atelierSubagentControl(ctx.params))
${routeAnchor}`);
  writeFileSync(index, code);
}
