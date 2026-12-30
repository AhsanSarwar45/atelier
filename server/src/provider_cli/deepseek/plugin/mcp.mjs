// The MCP servers of a chat: Atelier's own, and the ones the user added to the
// account.

import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';

import { kept, McpClient, words } from './dsh.mjs';

/** A name dsh takes. One it would refuse becomes a short one of its own. */
export function named(name) {
  if (/^[A-Za-z0-9_-]{1,32}$/.test(name)) return name;
  const plain = name.normalize('NFKD').replace(/[^A-Za-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 20);
  return `${plain || 'server'}_${createHash('sha256').update(name).digest('hex').slice(0, 8)}`;
}

/** The user's name of each server, by the name dsh has for it. */
const called = new Map();

/** The server and the method of an MCP tool, as the user knows them. */
export function target(tool) {
  const [server] = [...called.keys()]
    .filter((name) => tool.startsWith(`mcp__${name}__`))
    .sort((one, other) => other.length - one.length);
  return server && { server: called.get(server), method: tool.slice(`mcp__${server}__`.length) };
}

const pairs = (list) => Object.fromEntries((list ?? []).map(({ name, value }) => [name, value]));

/** A server as the protocol sends it. */
const sent = (server) =>
  server.url
    ? { name: server.name, url: server.url, headers: pairs(server.headers) }
    : { name: server.name, command: server.command, args: server.args ?? [], env: pairs(server.env) };

/** The servers in `mcp.json`, which `mcp.rs` writes. */
export async function added() {
  let text;
  try {
    text = await readFile(kept('mcp.json'), 'utf8');
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
  return Object.entries(JSON.parse(text).mcpServers ?? {})
    .filter(([, server]) => server.disabled !== true)
    .map(([name, server]) => ({ name, ...server }));
}

/** Connect the agent to its servers. One that does not start leaves the chat without its tools. */
export async function connect(agentCtx, cwd, servers, own) {
  const all = new Map([...own, ...servers.map(sent)].map((server) => [server.name, server]));
  await Promise.all(
    [...all.values()].map(async (server) => {
      const reached = server.url
        ? { transport: 'streamable-http', url: server.url, headers: server.headers ?? {} }
        : { transport: 'stdio', command: server.command, args: server.args ?? [], env: server.env ?? {}, cwd };
      const serverName = named(server.name);
      called.set(serverName, server.name);
      try {
        const config = McpClient.Config({ serverName, ...reached });
        await agentCtx.plugin(McpClient, reached.env ? { ...config, env: reached.env } : config);
      } catch (error) {
        process.stderr.write(`The MCP server ${server.name} did not start: ${words(error)}\n`);
      }
    })
  );
}
