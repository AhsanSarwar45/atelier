// End everything a chat's agent does and keep the agent's process.
//
// `session/cancel` interrupts the turn, and the CLI ends the turn's subagents
// with it, but a command that runs in the background goes on and wakes the
// agent when it ends (measured 2026-12-30, CLI 2.1.358). So
// `_atelier/session/stop-all` interrupts, then stops each task that is left.
export function patchStopAll(source) {
  const method = '  async newSession(params: NewSessionRequest): Promise<NewSessionResponse> {';
  const route = '    .onRequest(methods.agent.session.new, (ctx) => agent.newSession(ctx.params))';
  if (source.split(method).length !== 2 || source.split(route).length !== 2) {
    throw new Error('Claude stop-all anchors changed; audit the stop-all patch');
  }
  const handler = `  async atelierStopAll(params: { sessionId: string }): Promise<{ ok: true }> {
    const session = this.sessions[params.sessionId];
    if (!session) {
      throw RequestError.invalidParams({ sessionId: params.sessionId }, "Unknown session");
    }
    await this.cancel({ sessionId: params.sessionId });
    await Promise.all([...session.liveBackgroundTasks.keys()].map(async (task: string) => {
      try {
        await session.query.stopTask(task);
      } catch (error) {
        // One that ended meanwhile is what was asked for.
        if (session.liveBackgroundTasks.has(task)) throw error;
      }
    }));
    return { ok: true };
  }

${method}`;
  const request = `    .onRequest(
      "_atelier/session/stop-all",
      {
        parse: (raw: unknown) => {
          const value = raw as { sessionId?: unknown } | null;
          if (typeof value?.sessionId !== "string" || value.sessionId.length === 0) {
            throw RequestError.invalidParams(raw, "sessionId is required");
          }
          return { sessionId: value.sessionId };
        },
      },
      (ctx) => agent.atelierStopAll(ctx.params),
    )
${route}`;
  return source.replace(method, () => handler).replace(route, () => request);
}
