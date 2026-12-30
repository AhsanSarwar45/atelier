// The MCP servers of a chat: Atelier's own, and the ones the user added to the
// account. dsh connects each to the main agent alone.

import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';

import { kept, McpClient, wait, words } from './dsh.mjs';

/** A name dsh takes. One it would refuse becomes a short one of its own. */
export function named(name) {
  if (/^[A-Za-z0-9_-]{1,32}$/.test(name)) return name;
  const plain = name.normalize('NFKD').replace(/[^A-Za-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 20);
  return `${plain || 'server'}_${createHash('sha256').update(name).digest('hex').slice(0, 8)}`;
}

/** The servers of all chats, by the name dsh has for each. */
const known = new Map();

function serverOf(tool) {
  const names = [...known.keys()].filter((name) => tool.startsWith(`mcp__${name}__`));
  return names.sort((one, other) => other.length - one.length)[0];
}

/** The server and the method of an MCP tool, as the user knows them. */
export function target(tool) {
  const server = serverOf(tool);
  return server && { server: known.get(server).name, method: tool.slice(`mcp__${server}__`.length) };
}

/** Whether a tool is from a server or a connector the user added, and not one of Atelier's own. */
export const isUsers = (tool) => known.get(serverOf(tool))?.users ?? false;

export const isMcp = (tool) => tool.startsWith('mcp__');

const pairs = (list) => Object.fromEntries((list ?? []).map(({ name, value }) => [name, value]));

/** A server as the protocol sends it. One with an address is a connector of the user's. */
const sent = (server) =>
  server.url
    ? { name: server.name, url: server.url, headers: pairs(server.headers), users: true }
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

/** Start one server. Gives whether it is connected, once the first attempt has ended. */
async function start(agentCtx, cwd, server) {
  const reached = server.url
    ? { transport: 'streamable-http', url: server.url, headers: server.headers ?? {} }
    : { transport: 'stdio', command: server.command, args: server.args ?? [], env: server.env ?? {}, cwd };
  const config = McpClient.Config({ serverName: named(server.name), ...reached });
  // dsh tells the state of a server only to what mounts it this way.
  const { ready } = McpClient.McpClientHost.prototype.mount.call(
    { ownerContext: agentCtx },
    reached.env ? { ...config, env: reached.env } : config
  );
  return (await ready).current().state === 'connected';
}

/**
 * Connect the agent to its servers: the ones the user added (`own`), and those
 * Atelier sends. Gives the names of the user's that are not connected when all
 * have tried, or after `patience`. dsh goes on trying.
 */
export async function connect(agentCtx, cwd, servers, own, patience) {
  const users = own.map((server) => [server.name, { ...server, users: true }]);
  const all = new Map([...users, ...servers.map((server) => [server.name, sent(server)])]);
  const missing = new Set(own.map(({ name }) => name));
  const attempts = [...all.values()].map(async (server) => {
    known.set(named(server.name), server);
    try {
      if (await start(agentCtx, cwd, server)) missing.delete(server.name);
    } catch (error) {
      process.stderr.write(`The MCP server ${server.name} did not start: ${words(error)}\n`);
    }
  });
  await Promise.race([Promise.all(attempts), ...(patience ? [wait(patience)] : [])]);
  return [...missing];
}
