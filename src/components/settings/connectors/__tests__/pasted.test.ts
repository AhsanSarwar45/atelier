/** What a person can paste into Add connector. */
import { describe, expect, it } from 'vitest';

import { joinCommand, readPasted, serviceOf, splitCommand } from '@/components/settings/connectors/pasted';
import type { ConnectorService } from '@/workbench/connectors';

describe('a pasted server', () => {
  it.each([
    ['https://mcp.slack.com/mcp', { name: 'slack', url: 'https://mcp.slack.com/mcp' }],
    ['http://localhost:3845/mcp', { name: 'localhost', url: 'http://localhost:3845/mcp' }],
    ['npx -y @upstash/context7-mcp@latest', { name: 'context7', command: 'npx', args: ['-y', '@upstash/context7-mcp@latest'] }],
    ['$ npx @playwright/mcp@latest', { name: 'playwright', command: 'npx', args: ['@playwright/mcp@latest'] }],
    ['uvx mcp-server-fetch', { name: 'fetch', command: 'uvx', args: ['mcp-server-fetch'] }],
    ['API_KEY="a b" npx -y exa-mcp-server', { name: 'exa', command: 'npx', args: ['-y', 'exa-mcp-server'], env: { API_KEY: 'a b' } }],
    [
      'docker run -i --rm -e GITHUB_TOKEN ghcr.io/github/github-mcp-server',
      { name: 'github', command: 'docker', args: ['run', '-i', '--rm', '-e', 'GITHUB_TOKEN', 'ghcr.io/github/github-mcp-server'] },
    ],
    ['/usr/bin/my-tool --stdio', { name: 'my-tool', command: '/usr/bin/my-tool', args: ['--stdio'] }],
  ])('%s', (text, server) => {
    expect(readPasted(text)).toEqual([server]);
  });

  it.each([
    ['claude mcp add --transport http stripe https://mcp.stripe.com', { name: 'stripe', url: 'https://mcp.stripe.com' }],
    [
      'claude mcp add --transport http stripe https://mcp.stripe.com --header "Authorization: Bearer x:y"',
      { name: 'stripe', url: 'https://mcp.stripe.com', headers: { Authorization: 'Bearer x:y' } },
    ],
    [
      'claude mcp add --scope user airtable --env AIRTABLE_API_KEY=key -- npx -y airtable-mcp-server --env x',
      { name: 'airtable', command: 'npx', args: ['-y', 'airtable-mcp-server', '--env', 'x'], env: { AIRTABLE_API_KEY: 'key' } },
    ],
    ['codex mcp add context7 -- npx -y @upstash/context7-mcp', { name: 'context7', command: 'npx', args: ['-y', '@upstash/context7-mcp'] }],
    ['codex mcp add figma --url https://mcp.figma.com/mcp', { name: 'figma', url: 'https://mcp.figma.com/mcp' }],
    ['gemini mcp add -t http -H "X-Key: 1" docs https://docs.example.com/mcp', { name: 'docs', url: 'https://docs.example.com/mcp', headers: { 'X-Key': '1' } }],
    ['gemini mcp add -e A=1 B=2 local \\\n  python server.py', { name: 'local', command: 'python', args: ['server.py'], env: { A: '1', B: '2' } }],
    [`claude mcp add-json weather '{"command":"weather-cli","args":["--k","v"]}'`, { name: 'weather', command: 'weather-cli', args: ['--k', 'v'] }],
  ])('from a provider’s own line: %s', (text, server) => {
    expect(readPasted(text)).toEqual([server]);
  });

  const github = { command: 'npx', args: ['-y', '@modelcontextprotocol/server-github'], env: { TOKEN: 'x' } };
  it.each([
    [{ mcpServers: { github } }],
    [{ servers: { github } }],
    [{ mcp: { servers: { github } } }],
    [{ github }],
    [github],
    [{ github: { command: [github.command, ...github.args], environment: github.env } }],
  ])('from JSON: %j', (json) => {
    expect(readPasted(JSON.stringify(json, null, 2))).toEqual([{ name: 'github', ...github }]);
  });

  it('from JSON with a server that is called "mcp"', () => {
    expect(readPasted('{"mcpServers": {"mcp": {"url": "https://docs.example.com/x"}}}')).toEqual([{ name: 'mcp', url: 'https://docs.example.com/x' }]);
  });

  it('from a part of a file', () => {
    expect(readPasted('"docs": {\n  "url": "https://docs.example.com/mcp",\n},')).toEqual([{ name: 'docs', url: 'https://docs.example.com/mcp' }]);
  });

  it('gives every server of a file', () => {
    expect(readPasted(JSON.stringify({ mcpServers: { a: { url: 'https://a.dev' }, b: { command: 'b' }, c: {} } })).map((s) => s.name)).toEqual(['a', 'b']);
  });

  it.each([
    ['"/opt/My Tools/server" --mcp', '/opt/My Tools/server', ['--mcp']],
    ['"npx" -y exa-mcp-server', 'npx', ['-y', 'exa-mcp-server']],
    ['{"x": {"command": "/opt/My Tools/server"}}', '/opt/My Tools/server', undefined],
    ['{"x": {"command": "npx -y exa-mcp-server"}}', 'npx', ['-y', 'exa-mcp-server']],
  ])('finds the program of %s', (text, command, args) => {
    const [server] = readPasted(text);
    expect([server?.command, server?.args]).toEqual([command, args]);
  });

  it.each(['', 'slack', 'docker', 'node red', 'go to meeting', 'google drive', '{', '{"a":1}', 'https://', '[1]'])('is not “%s”', (text) => {
    expect(readPasted(text)).toEqual([]);
  });
});

it('a command line comes back as it was split', () => {
  const words = ['npx', '-y', 'a b', "it's", '--x=1'];
  expect(splitCommand(joinCommand(words))).toEqual(words);
});

it('a known service is offered for its address and its packages', () => {
  const slack = { id: 'slack', own: { urls: ['https://mcp.slack.com/mcp'], packages: ['@modelcontextprotocol/server-slack'] } } as ConnectorService;
  const found = (text: string) => serviceOf(readPasted(text)[0]!, [slack])?.id;
  expect(found('https://mcp.slack.com/mcp/')).toBe('slack');
  expect(found('npx -y @modelcontextprotocol/server-slack@1.2.0')).toBe('slack');
  expect(found('npx -y other')).toBeUndefined();
  expect(found('https://example.com/mcp')).toBeUndefined();

  // A host alone stands for every address on it.
  const linear = { id: 'linear', own: { urls: ['mcp.linear.app'] } } as ConnectorService;
  expect(serviceOf(readPasted('https://mcp.linear.app/sse')[0]!, [linear])?.id).toBe('linear');
});
