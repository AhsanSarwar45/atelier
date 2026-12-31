import { createHash, randomUUID } from 'node:crypto';
import { createServer, type IncomingMessage, type Server } from 'node:http';

/**
 * A stand-in for a service with an MCP server: its sign-in page, its tokens and
 * two tools, one that reads and one that writes. It has one user, you@acme.com.
 */
export interface StandInService {
  /** The refresh tokens it has given and not taken back: one for each sign-in. */
  signIns: Set<string>;
  close: () => Promise<void>;
}

const TOOLS = [
  { name: 'search', description: 'Search the notes', annotations: { readOnlyHint: true }, inputSchema: { type: 'object', properties: {} } },
  { name: 'write', description: 'Write a note', annotations: { readOnlyHint: false }, inputSchema: { type: 'object', properties: {} } },
];

async function bodyOf(request: IncomingMessage): Promise<string> {
  let body = '';
  for await (const part of request) body += part;
  return body;
}

/** Serves at the address of the service's definition. */
export async function serve(address: string): Promise<StandInService> {
  const { origin, port, pathname: mcp } = new URL(address);
  const signIns = new Set<string>();
  const access = new Set<string>();
  /** The codes it has handed out, with the challenge each has to be answered with. */
  const codes = new Map<string, string>();

  const server: Server = createServer(async (request, response) => {
    const { pathname, searchParams } = new URL(request.url!, origin);
    const body = await bodyOf(request);
    const form = new URLSearchParams(body);
    const json = (status: number, answer: unknown, headers = {}) => response.writeHead(status, { 'content-type': 'application/json', ...headers }).end(JSON.stringify(answer));
    const signedIn = access.has((request.headers.authorization ?? '').replace('Bearer ', ''));

    if (pathname.startsWith('/.well-known/oauth-protected-resource')) return json(200, { resource: address, authorization_servers: [origin], scopes_supported: ['notes'] });
    if (pathname.startsWith('/.well-known/oauth-authorization-server')) {
      return json(200, {
        issuer: origin,
        authorization_endpoint: `${origin}/authorize`,
        token_endpoint: `${origin}/token`,
        registration_endpoint: `${origin}/register`,
        revocation_endpoint: `${origin}/revoke`,
        response_types_supported: ['code'],
        code_challenge_methods_supported: ['S256'],
        token_endpoint_auth_methods_supported: ['none'],
      });
    }
    if (pathname === '/register') return json(201, { client_id: 'atelier', redirect_uris: JSON.parse(body).redirect_uris, token_endpoint_auth_method: 'none' });
    if (pathname === '/authorize') {
      const code = randomUUID();
      codes.set(code, searchParams.get('code_challenge')!);
      const back = new URL(searchParams.get('redirect_uri')!);
      back.searchParams.set('code', code);
      back.searchParams.set('state', searchParams.get('state')!);
      const page = `<!doctype html><title>Acme Notes</title><h1>Atelier wants access</h1><a href="${back.href.replaceAll('&', '&amp;')}">Allow as you@acme.com</a>`;
      return response.writeHead(200, { 'content-type': 'text/html' }).end(page);
    }
    if (pathname === '/token') {
      const code = form.get('code') ?? '';
      const answered = createHash('sha256').update(form.get('code_verifier') ?? '').digest('base64url');
      if (codes.get(code) !== answered) return json(400, { error: 'invalid_grant' });
      codes.delete(code);
      const [token, refresh] = [randomUUID(), randomUUID()];
      access.add(token);
      signIns.add(refresh);
      return json(200, { access_token: token, refresh_token: refresh, token_type: 'Bearer', expires_in: 3600 });
    }
    if (pathname === '/revoke') {
      signIns.delete(form.get('token')!);
      return json(200, {});
    }
    if (pathname === '/userinfo' && signedIn) return json(200, { workspace: 'Acme', email: 'you@acme.com' });
    if (pathname === mcp && !signedIn) {
      return json(401, { error: 'invalid_token' }, { 'www-authenticate': `Bearer resource_metadata="${origin}/.well-known/oauth-protected-resource${mcp}"` });
    }
    if (pathname === mcp && request.method === 'POST') {
      const { id, method, params } = JSON.parse(body);
      // A message with no id is a notice, which gets no answer.
      if (id === undefined) return response.writeHead(202).end();
      const answers: Record<string, unknown> = {
        initialize: { protocolVersion: params?.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'acme-notes', version: '1' } },
        'tools/list': { tools: TOOLS },
      };
      return json(200, { jsonrpc: '2.0', id, result: answers[method] ?? {} });
    }
    return json(404, { error: 'not_found' });
  });
  await new Promise<void>((resolve, reject) => server.once('error', reject).listen(Number(port), '127.0.0.1', resolve));
  return {
    signIns,
    close: () =>
      new Promise((resolve) => {
        server.close(() => resolve());
        server.closeAllConnections();
      }),
  };
}
