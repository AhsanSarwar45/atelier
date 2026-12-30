// End everything a chat's agent does and keep the agent's process.
//
// Codex's `turn/interrupt` ends one thread's turn and nothing else: the
// chat's subagents and every command that runs in a terminal go on (measured
// 2026-12-30, Codex 0.180.0). So `_atelier/session/stop-all` interrupts each
// thread of the chat and ends each thread's terminals.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

function insert(file, ...places) {
  let code = readFileSync(file, 'utf8');
  for (const [anchor, added] of places) {
    if (code.split(anchor).length !== 2) {
      throw new Error(`codex-acp changed at ${JSON.stringify(anchor)}; audit the stop-all patch`);
    }
    code = code.replace(anchor, () => `${added}\n${anchor}`);
  }
  writeFileSync(file, code);
}

export function patchStopAll(source) {
  const src = join(source, 'src');
  insert(join(src, 'CodexAppServerClient.ts'), [
    '    async turnInterrupt(params: TurnInterruptParams): Promise<TurnInterruptResponse> {',
    `    async atelierEndTerminals(threadId: string): Promise<void> {
        await this.sendRequest({ method: "thread/backgroundTerminals/clean", params: { threadId } } as unknown as CodexRequest);
    }
`,
  ]);
  insert(join(src, 'CodexAcpClient.ts'), [
    '    async turnInterrupt(params: { threadId: string, turnId: string }): Promise<void> {',
    `    async atelierEndTerminals(threadId: string): Promise<void> {
        await this.codexClient.atelierEndTerminals(threadId);
    }

    /** The threads Codex has open: this chat's, its subagents' and any other chat's. */
    async atelierOpenThreads(): Promise<string[]> {
        const ids: string[] = [];
        let cursor: string | null = null;
        do {
            const page = await this.codexClient.threadLoadedList({ cursor });
            ids.push(...page.data);
            cursor = page.nextCursor;
        } while (cursor);
        return ids;
    }
`,
  ]);
  insert(join(src, 'CodexAcpServer.ts'), [
    '    async extMethod(method: string, params: Record<string, unknown>): Promise<Record<string, unknown>> {',
    `    async atelierStopAll(params: {sessionId: string}): Promise<{ok: true}> {
        if (!this.sessions.has(params.sessionId)) {
            throw RequestError.invalidParams(undefined, \`Unknown session: \${params.sessionId}\`);
        }
        const client = this.codexAcpClient;
        // The main agent first, so that it does not start more.
        await this.cancel({sessionId: params.sessionId});
        await this.runWithProcessCheck(async () => {
            const root = await client.readSessionThread(params.sessionId);
            const open = (await client.atelierOpenThreads()).filter(id => id !== root.id);
            const threads = await Promise.all(open.map(id => client.readSessionThread(id).catch(() => null)));
            const below = threads.filter(thread => thread !== null && thread.sessionId === root.sessionId);
            await Promise.all(below.map(async thread => {
                const turn = thread!.turns.find(one => one.status === "inProgress");
                // One that ended meanwhile is what was asked for.
                if (turn) await client.turnInterrupt({threadId: thread!.id, turnId: turn.id}).catch(() => undefined);
            }));
            await Promise.all([root.id, ...below.map(thread => thread!.id)].map(id => client.atelierEndTerminals(id)));
        });
        return {ok: true};
    }
`,
  ]);
  insert(join(src, 'index.ts'), [
    'const sessionSteerParamsParser = z.object({',
    `const atelierStopAllParamsParser = z.object({ sessionId: z.string().min(1) });
`,
  ], [
    '        .onRequest(SESSION_STEERING_METHOD, sessionSteerParamsParser, (ctx) => getAgent().extMethod(SESSION_STEERING_METHOD, ctx.params))',
    '        .onRequest("_atelier/session/stop-all", atelierStopAllParamsParser, (ctx) => getAgent().atelierStopAll(ctx.params))',
  ]);
}
