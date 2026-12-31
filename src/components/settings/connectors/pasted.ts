/**
 * What a person pasted into the Add connector box, as the servers it
 * describes: an address, a command line, a provider CLI's `mcp add` line, or
 * the JSON of a settings file. Anything else is a search, and gives nothing.
 */
import type { ConnectorService, CustomServer } from '@/workbench/connectors';

type Words = Record<string, string>;

const VARIABLE = /^[A-Za-z_][A-Za-z0-9_]*=/;
const ADDRESS = /^https?:\/\/\S+$/i;

export function readPasted(text: string): CustomServer[] {
  const pasted = text.trim().replace(/^\$\s+/, '');
  if (!pasted) return [];
  if (pasted.startsWith('{')) return fromJson(pasted);
  // A part of a settings file, or a command line whose program is in quotes.
  const inFile = pasted.startsWith('"') ? fromJson(pasted) : [];
  if (inFile.length > 0) return inFile;
  if (ADDRESS.test(pasted)) return hostOf(pasted) ? [{ name: nameOfAddress(pasted), url: pasted }] : [];
  return fromCommandLine(pasted);
}

/** The words of a command line, as a shell splits them. */
export function splitCommand(line: string): string[] {
  const words: string[] = [];
  let word: string | null = null;
  let quote = '';
  for (let i = 0; i < line.length; i++) {
    const char = line[i]!;
    if (quote) {
      if (char === quote) quote = '';
      else if (char === '\\' && quote === '"' && /["\\$`]/.test(line[i + 1] ?? '')) word += line[++i]!;
      else word += char;
    } else if (char === "'" || char === '"') {
      quote = char;
      word ??= '';
    } else if (char === '\\' && i + 1 < line.length) {
      const next = line[++i]!;
      // At the end of a line it joins the next one.
      if (next !== '\n' && next !== '\r') word = (word ?? '') + next;
    } else if (/\s/.test(char)) {
      if (word !== null) words.push(word);
      word = null;
    } else {
      word = (word ?? '') + char;
    }
  }
  if (word !== null) words.push(word);
  return words;
}

/** A command line as a person types it, with the words that need quotes in them. */
export function joinCommand(words: string[]): string {
  return words.map((word) => (/^[\w@%+=:,./~-]+$/.test(word) ? word : `'${word.replace(/'/g, "'\\''")}'`)).join(' ');
}

/** Programs that start servers and are never a word to search for. */
const LAUNCHERS = new Set(['npx', 'pnpx', 'bunx', 'uvx', 'pipx']);
/** Programs that are also ordinary words: a command only when what follows looks like one. */
const PROGRAMS = new Set(['npm', 'pnpm', 'yarn', 'bun', 'node', 'deno', 'uv', 'python', 'python3', 'docker', 'podman', 'go', 'cargo', 'java']);

function fromCommandLine(line: string): CustomServer[] {
  const words = splitCommand(line);
  if (words[1] === 'mcp' && words[2] === 'add') return fromAddLine(words.slice(3));
  if (words[1] === 'mcp' && words[2] === 'add-json') {
    const at = words.findIndex((word) => word.startsWith('{'));
    return at > 3 ? fromJson(words[at]!).map((found) => ({ ...found, name: words[at - 1]! })) : [];
  }

  const env: Words = {};
  while (words[0] && VARIABLE.test(words[0])) addVariable(env, words.shift()!);
  const [command, ...args] = words;
  if (!command) return [];
  const program = command.split(/[\\/]/).pop()!.replace(/\.(exe|cmd)$/i, '');
  const starts =
    PATH.test(command) ||
    Object.keys(env).length > 0 ||
    (LAUNCHERS.has(program) && args.length > 0) ||
    (PROGRAMS.has(program) && args.some((arg) => /^(-|run$|exec$|dlx$|tool$)|[/\\@]|\.\w+$/.test(arg)));
  return starts ? [server({ name: nameOfCommand(command, args), command, args, env })] : [];
}

/** Options of the `mcp add` lines that are followed by a value this does not need. */
const SKIPPED = new Set(['-s', '--scope', '--timeout', '--description', '--include-tools', '--exclude-tools', '--callback-port', '--client-id', '--bearer-token-env-var', '--cwd']);

function fromAddLine(words: string[]): CustomServer[] {
  const env: Words = {};
  const headers: Words = {};
  let name = '';
  let url = '';
  let command: string[] = [];
  let into: 'env' | null = null;

  for (let i = 0; i < words.length; i++) {
    const [word, joined] = option(words[i]!);
    const value = () => joined ?? words[++i] ?? '';
    if (word === '--') {
      command = words.slice(i + 1);
      break;
    }
    if (word === '-e' || word === '--env') {
      addVariable(env, value());
      into = 'env';
      continue;
    }
    // One --env can be followed by several.
    if (into && VARIABLE.test(word)) {
      addVariable(env, word);
      continue;
    }
    into = null;
    if (word === '-H' || word === '--header') addHeader(headers, value());
    else if (word === '--url') url = value();
    else if (word === '-t' || word === '--transport') value();
    else if (SKIPPED.has(word)) value();
    else if (word.startsWith('-')) continue;
    else if (!name) name = word;
    else if (ADDRESS.test(word)) url = word;
    else if (!url) {
      command = words.slice(i);
      break;
    }
  }

  const [first, ...args] = command;
  // An address after `--`, as some guides write it.
  if (first && ADDRESS.test(first)) url = first;
  if (url) return ADDRESS.test(url) ? [server({ name: name || nameOfAddress(url), url, headers })] : [];
  return first ? [server({ name: name || nameOfCommand(first, args), command: first, args, env })] : [];
}

/** `--name=value` as its two halves. */
function option(word: string): [string, string | undefined] {
  const parts = /^(--[\w-]+)=([\s\S]*)$/.exec(word);
  return parts ? [parts[1]!, parts[2]!] : [word, undefined];
}

function addVariable(env: Words, word: string) {
  const at = word.indexOf('=');
  if (at > 0) env[word.slice(0, at)] = word.slice(at + 1);
}

function addHeader(headers: Words, line: string) {
  const at = line.indexOf(':');
  if (at > 0) headers[line.slice(0, at).trim()] = line.slice(at + 1).trim();
}

/** The keys a settings file keeps its servers under. */
const HOLDERS = ['mcpServers', 'servers', 'mcp_servers', 'mcp', 'context_servers'];

function fromJson(text: string): CustomServer[] {
  const read = parseLoosely(text);
  if (!isObject(read)) return [];
  let servers = read;
  // One can be in another, as in "mcp": { "servers": … }. A server can have the name of one.
  const inside = () => HOLDERS.map((holder) => servers[holder]).find((held): held is Record<string, unknown> => isObject(held) && !fromEntry('', held));
  for (let held = inside(); held; held = inside()) servers = held;
  const alone = fromEntry('', servers);
  if (alone) return [alone];
  return Object.entries(servers).flatMap(([name, entry]) => fromEntry(name, entry) ?? []);
}

/** A guide often shows a part of a file, without the braces around it or with a comma left at the end. */
function parseLoosely(text: string): unknown {
  const tidy = text.replace(/,\s*$/, '');
  const noCommas = tidy.replace(/,(\s*[}\]])/g, '$1');
  for (const attempt of [text, tidy, `{${tidy}}`, noCommas, `{${noCommas}}`]) {
    try {
      return JSON.parse(attempt);
    } catch {
      // The next way of reading it.
    }
  }
  return null;
}

function fromEntry(name: string, entry: unknown): CustomServer | null {
  if (!isObject(entry)) return null;
  const url = [entry.url, entry.serverUrl, entry.httpUrl].find((u): u is string => typeof u === 'string' && ADDRESS.test(u));
  if (url) return server({ name: name || text(entry.name) || nameOfAddress(url), url, headers: words(entry.headers ?? entry.http_headers) });
  const line = programOf(entry);
  const [command, ...first] = line;
  if (!command) return null;
  const args = [...first, ...strings(entry.args)];
  return server({ name: name || text(entry.name) || nameOfCommand(command, args), command, args, env: words(entry.env ?? entry.environment) });
}

const PATH = /^(~?[\\/]|\.{1,2}[\\/]|[A-Za-z]:[\\/])/;

/**
 * The words of an entry's `command`. Some files keep the command and its
 * arguments in one list, others in one text. A path is one word: a folder on
 * the way to it can have a space in its name.
 */
function programOf({ command, args }: Record<string, unknown>): string[] {
  if (Array.isArray(command)) return strings(command);
  const program = text(command).trim();
  if (!program) return [];
  return args === undefined && !PATH.test(program) ? splitCommand(program) : [program];
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function text(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v) => ['string', 'number', 'boolean'].includes(typeof v)).map(String) : [];
}

function words(value: unknown): Words {
  return isObject(value) ? Object.fromEntries(Object.entries(value).filter(([, v]) => ['string', 'number', 'boolean'].includes(typeof v)).map(([k, v]) => [k, String(v)])) : {};
}

/** Without the parts that are empty. */
function server({ args, env, headers, ...rest }: CustomServer): CustomServer {
  return {
    ...rest,
    ...(args?.length && { args }),
    ...(env && Object.keys(env).length > 0 && { env }),
    ...(headers && Object.keys(headers).length > 0 && { headers }),
  };
}

function hostOf(address: string): string | null {
  try {
    return new URL(address).hostname;
  } catch {
    return null;
  }
}

/** "mcp.slack.com" is "slack". */
function nameOfAddress(address: string): string {
  const host = hostOf(address) ?? '';
  if (!/[a-z]/i.test(host) || !host.includes('.')) return host;
  const parts = host.split('.').slice(0, -1);
  while (parts.length > 1 && /^(co|com|org|net|ac|gov)$/.test(parts[parts.length - 1]!)) parts.pop();
  return parts.filter((part) => !/^(www|api|mcp)$/.test(part)).pop() ?? parts[parts.length - 1]!;
}

/** Options of `docker run` that are followed by a value. */
const DOCKER_VALUES = new Set(['-e', '--env', '--env-file', '-v', '--volume', '--mount', '--name', '-p', '--publish', '--network', '-w', '--workdir', '-u', '--user', '--entrypoint', '--platform', '--pull']);

/** The package, image or file a command starts. */
export function packageOf(command: string, args: string[]): string {
  const program = command.split(/[\\/]/).pop()!;
  const named = args.findIndex((arg) => arg === '-p' || arg === '--package' || arg === '--from');
  const container = program === 'docker' || program === 'podman';
  if (!container && named >= 0 && args[named + 1]) return args[named + 1]!;
  if (args[0] === '-m' && args[1]) return args[1];
  for (let i = 0; i < args.length; i++) {
    const arg = args[i]!;
    if (container && DOCKER_VALUES.has(arg)) i++;
    else if (!arg.startsWith('-') && !/^(run|exec|dlx|tool|x)$/.test(arg)) return arg;
  }
  return program;
}

function nameOfCommand(command: string, args: string[]): string {
  const parts = withoutVersion(packageOf(command, args))
    .split(/[\\/]/)
    .map((part) => part.replace(/^@/, '').replace(/\.(m?js|ts|py|exe|jar)$/, ''))
    .filter((part) => part && !/^(index|main|dist|build|src|bin|~|\.{1,2})$/.test(part));
  const plain = (part: string) => part.replace(/^(mcp-server-|mcp-|server-)/, '').replace(/(-mcp-server|-mcp|-server|_mcp)$/, '');
  const last = parts.pop() ?? '';
  // "@playwright/mcp" goes by its owner.
  return /^(mcp|server|mcp-server)$/.test(last) ? plain(parts.pop() ?? last) : plain(last) || last || command;
}

function withoutVersion(name: string): string {
  return name.replace(/(?<=.)[@:][^/\\@:]*$/, '');
}

/** The service whose own server this is, so it can be offered in its place. */
export function serviceOf(server: CustomServer, services: ConnectorService[]): ConnectorService | null {
  const address = server.url && withoutScheme(server.url);
  const name = server.command && withoutVersion(packageOf(server.command, server.args ?? [])).toLowerCase();
  return (
    services.find((service) => {
      if (address) return service.own?.urls?.some((url) => isAddressOf(withoutScheme(url), address));
      return service.own?.packages?.some((known) => known.toLowerCase() === name);
    }) ?? null
  );
}

/** `known` is an address, or a host alone for everything on it. */
function isAddressOf(known: string, address: string): boolean {
  return known === address || (!known.includes('/') && known === address.split('/')[0]);
}

function withoutScheme(address: string): string {
  return address.replace(/^https?:\/\//i, '').replace(/[?#].*$/, '').replace(/\/+$/, '').toLowerCase();
}
