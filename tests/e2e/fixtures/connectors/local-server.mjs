// An MCP server on standard input and output, with one tool that reads.
// Usage: node local-server.mjs <name>
import { createInterface } from 'node:readline';

const name = process.argv[2];
const tools = [{ name: 'whoami', description: 'Who is signed in', annotations: { readOnlyHint: true }, inputSchema: { type: 'object', properties: {} } }];

const answers = {
  initialize: ({ protocolVersion }) => ({ protocolVersion, capabilities: { tools: {} }, serverInfo: { name, version: '1' } }),
  'tools/list': () => ({ tools }),
};

for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  // A message with no id is a notice, which gets no answer.
  if (id === undefined) continue;
  process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', id, result: answers[method]?.(params) ?? {} })}\n`);
}
