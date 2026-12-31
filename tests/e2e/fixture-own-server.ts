import { join } from 'node:path';

import { expect, type APIRequestContext } from '@playwright/test';

/**
 * An MCP server in an account's own settings, as somebody has it who used the
 * provider's CLI before Atelier. The app shows and imports such a server, and
 * has no form to add one: what is added in the app is a connector.
 */
export async function addOwnServer(
  request: APIRequestContext,
  { provider, profileId = 'system', id, config }: { provider: string; profileId?: string; id: string; config: Record<string, unknown> },
): Promise<void> {
  const ask = async (type: string, more = {}) => {
    const answer = await request.post('/api/workbench/command', { data: { type, provider, scope: 'account', profileId, ...more } });
    expect(answer.ok(), await answer.text()).toBeTruthy();
    return (await answer.json()) as { places: { source: string }[]; servers: { id: string }[] };
  };
  const { places } = await ask('mcp.list');
  const { servers } = await ask('mcp.add', { source: places[0].source, id, config });
  expect(servers.map((server) => server.id)).toContain(id);
}

/** A command that starts a small MCP server with this name. It needs no network. */
export const localServer = (name: string) => ({ command: 'node', args: [join(__dirname, 'fixtures/connectors/local-server.mjs'), name] });
