/**
 * The executable command inside the programs that launch it.
 *
 * A command may be started through `/bin/bash -lc`, `sudo`, `ssh` or a
 * container. None of those wrappers says what the work is. What a provider
 * wraps around a command is removed by its adapter on the server.
 *
 * This module only removes syntax whose grammar it knows. It never expands
 * shell values, reads a script, or searches arbitrary tool input for
 * command-looking strings. An uncertain value stays opaque.
 */

export type CommandConfidence = 'schema' | 'parsed' | 'opaque';

export interface CommandBoundary {
  kind: 'shell' | 'remote' | 'container' | 'user' | 'environment' | 'limit' | 'package' | 'proxy';
  via: string;
  target?: string;
}

export interface SemanticCommand {
  /** The command text whose executable and arguments decide categorization. */
  command: string;
  /** Transport peeled on the way in, outside first. */
  boundaries: CommandBoundary[];
  confidence: CommandConfidence;
}

export interface NormalizedCommands {
  raw: unknown;
  commands: SemanticCommand[];
  status: 'complete' | 'partial' | 'opaque';
}

interface Word {
  value: string;
  start: number;
  end: number;
}

const SHELLS = new Set(['bash', 'sh', 'zsh', 'dash', 'fish']);
const MOST_DEPTH = 8;

const basename = (value: string): string => value.replace(/\\/g, '/').split('/').pop() ?? value;

/** Render argv without turning spaces or shell operators inside one argument into syntax. */
const shellArg = (value: string): string => {
  if (value === '') return "''";
  if (/^[A-Za-z0-9_@%+=:,./-]+$/.test(value)) return value;
  return `'${value.replace(/'/g, `'"'"'`)}'`;
};

/** A bounded POSIX-shell word reader. Operators end the current invocation. */
function shellWords(text: string): Word[] {
  const out: Word[] = [];
  let value = '';
  let start = -1;
  let quote = '';

  const finish = (end: number): void => {
    if (start < 0) return;
    out.push({ value, start, end });
    value = '';
    start = -1;
  };

  for (let i = 0; i < text.length; i++) {
    const char = text.charAt(i);
    if (!quote && char === '\\' && (text.charAt(i + 1) === '\n' || text.charAt(i + 1) === '\r')) {
      if (text.charAt(i + 1) === '\r' && text.charAt(i + 2) === '\n') i++;
      i++;
      continue;
    }
    if (!quote && (char === ';' || char === '|' || char === '&' || char === '\n')) {
      finish(i);
      break;
    }
    if (!quote && /\s/.test(char)) {
      finish(i);
      continue;
    }
    if (start < 0) start = i;
    if (!quote && (char === "'" || char === '"')) {
      quote = char;
      continue;
    }
    if (quote && char === quote) {
      quote = '';
      continue;
    }
    if (char === '\\' && quote !== "'" && i + 1 < text.length) {
      value += text.charAt(++i);
      continue;
    }
    value += char;
  }
  finish(text.length);
  return out;
}

const from = (text: string, words: Word[], at: number): string | null => {
  const word = words[at];
  return word ? text.slice(word.start).trim() : null;
};

/** Options known to consume the following argv. */
function afterOptions(words: Word[], at: number, takesValue: ReadonlySet<string>): number {
  while (at < words.length) {
    const word = words[at]!.value;
    if (word === '--') return at + 1;
    if (!word.startsWith('-') || word === '-') return at;
    const ownValue = word.includes('=') || /^-[^-].+/.test(word) && !takesValue.has(word.slice(0, 2));
    if (!ownValue && takesValue.has(word)) at += 2;
    else at += 1;
  }
  return at;
}

const SUDO_VALUE = new Set(['-u', '--user', '-g', '--group', '-h', '--host', '-p', '--prompt', '-C', '--close-from']);
const SSH_VALUE = new Set(['-B', '-b', '-c', '-D', '-E', '-e', '-F', '-I', '-i', '-J', '-L', '-l', '-m', '-O', '-o', '-P', '-p', '-Q', '-R', '-S', '-W', '-w']);
const DOCKER_GLOBAL_VALUE = new Set(['--config', '--context', '--host', '-H', '--log-level']);
const DOCKER_EXEC_VALUE = new Set(['--detach-keys', '--env', '-e', '--env-file', '--user', '-u', '--workdir', '-w']);
const KUBECTL_GLOBAL_VALUE = new Set(['--context', '--namespace', '-n', '--cluster', '--user', '--kubeconfig', '--request-timeout']);
const KUBECTL_EXEC_VALUE = new Set(['--container', '-c', '--filename', '-f', '--pod-running-timeout']);
const COMPOSE_EXEC_VALUE = new Set(['--detach', '-d', '--env', '-e', '--index', '--privileged', '--user', '-u', '--workdir', '-w']);

/** A shell's own `-c`, before its script/operand; never a later child's flag. */
function shellCommandAt(words: readonly { value: string }[]): number {
  for (let at = 1; at < words.length; at++) {
    const option = words[at]!.value;
    if (option === '--') return -1;
    if (!option.startsWith('-') || option === '-') return -1;
    if (/^-[^-]*c/.test(option)) return at + 1 < words.length ? at + 1 : -1;
    if (['-O', '-o', '--rcfile', '--init-file'].includes(option)) at++;
  }
  return -1;
}

function directInner(text: string, words: Word[]): { command: string; boundary: CommandBoundary } | null {
  if (!words.length) return null;
  // Peeling one process out of a compound outer shell would discard the work
  // after its `;`, `&&`, pipe, or background marker. Compound parsing owns it.
  if (words[words.length - 1]!.end < text.trimEnd().length) return null;
  // Test assignments before basename: `NAME=/path/to/value` contains slashes,
  // but the value is not an executable path.
  if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(words[0]!.value)) {
    let at = 0;
    while (words[at] && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[at]!.value)) at++;
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'environment', via: 'assignment' } } : null;
  }

  const head = basename(words[0]!.value);

  if (SHELLS.has(head)) {
    const flag = shellCommandAt(words) - 1;
    if (flag < 0 || !words[flag + 1]) return null;
    return { command: words[flag + 1]!.value, boundary: { kind: 'shell', via: head } };
  }

  if (head === 'cmd.exe' || head === 'cmd') {
    const flag = words.findIndex((word, i) => i > 0 && /^\/c$/i.test(word.value));
    const command = flag < 0 ? null : from(text, words, flag + 1);
    return command ? { command, boundary: { kind: 'shell', via: head } } : null;
  }

  if (head === 'powershell' || head === 'powershell.exe' || head === 'pwsh') {
    const flag = words.findIndex((word, i) => i > 0 && /^-(?:command|c)$/i.test(word.value));
    const command = flag < 0 ? null : from(text, words, flag + 1);
    return command ? { command, boundary: { kind: 'shell', via: head } } : null;
  }

  if (head === 'env') {
    let at = 1;
    while (at < words.length) {
      const value = words[at]!.value;
      if (value === '-u' || value === '--unset' || value === '-C' || value === '--chdir') { at += 2; continue; }
      if (value.startsWith('-')) { at++; continue; }
      if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(value)) { at++; continue; }
      break;
    }
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'environment', via: head } } : null;
  }

  if (head === 'sudo' || head === 'doas') {
    const at = afterOptions(words, 1, head === 'sudo' ? SUDO_VALUE : new Set(['-u', '-C']));
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'user', via: head } } : null;
  }

  if (head === 'command' || head === 'exec' || head === 'nohup' || head === 'setsid' || head === 'nice' || head === 'stdbuf') {
    const values = head === 'nice' ? new Set(['-n', '--adjustment'])
      : head === 'stdbuf' ? new Set(['-i', '--input', '-o', '--output', '-e', '--error'])
        : new Set<string>();
    const at = afterOptions(words, 1, values);
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'environment', via: head } } : null;
  }

  if (head === 'timeout') {
    let at = afterOptions(words, 1, new Set(['-s', '--signal', '-k', '--kill-after']));
    if (words[at]) at++; // duration
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'limit', via: head } } : null;
  }

  if (head === 'ssh') {
    let at = afterOptions(words, 1, SSH_VALUE);
    const target = words[at]?.value;
    if (!target) return null;
    at++;
    if (words[at]?.value === '--') at++;
    const tail = words.slice(at);
    const command = tail.length === 1 ? tail[0]!.value : from(text, words, at);
    return command ? { command, boundary: { kind: 'remote', via: head, target } } : null;
  }

  if (head === 'docker' || head === 'podman') {
    let at = afterOptions(words, 1, DOCKER_GLOBAL_VALUE);
    const operation = words[at]?.value;
    if (operation === 'compose') {
      at = afterOptions(words, at + 1, new Set(['--ansi', '--env-file', '-f', '--file', '--profile', '--project-directory', '-p', '--project-name']));
      if (words[at]?.value !== 'exec') return null;
      at = afterOptions(words, at + 1, COMPOSE_EXEC_VALUE);
    } else {
      if (operation !== 'exec') return null;
      at = afterOptions(words, at + 1, DOCKER_EXEC_VALUE);
    }
    const target = words[at]?.value;
    if (!target) return null;
    at++;
    if (words[at]?.value === '--') at++;
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'container', via: operation === 'compose' ? `${head} compose exec` : `${head} exec`, target } } : null;
  }

  if (head === 'kubectl') {
    let at = afterOptions(words, 1, KUBECTL_GLOBAL_VALUE);
    if (words[at]?.value !== 'exec') return null;
    at = afterOptions(words, at + 1, KUBECTL_EXEC_VALUE);
    const target = words[at]?.value;
    if (!target) return null;
    at++;
    while (at < words.length && words[at]!.value !== '--') at++;
    if (words[at]?.value === '--') at++;
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'container', via: 'kubectl exec', target } } : null;
  }

  if (head === 'npx' || head === 'bunx') {
    const at = afterOptions(words, 1, new Set(['--package', '-p', '--cache']));
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'package', via: head } } : null;
  }
  if ((head === 'pnpm' || head === 'yarn') && words[1]?.value === 'exec') {
    const command = from(text, words, 2);
    return command ? { command, boundary: { kind: 'package', via: `${head} exec` } } : null;
  }
  if (head === 'npm' && words[1]?.value === 'exec') {
    const at = afterOptions(words, 2, new Set(['--package', '-p', '--call', '-c']));
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'package', via: 'npm exec' } } : null;
  }
  if (['uv', 'poetry', 'pipenv', 'rye', 'hatch'].includes(head) && words[1]?.value === 'run') {
    const command = from(text, words, 2);
    return command ? { command, boundary: { kind: 'environment', via: `${head} run` } } : null;
  }
  if (head === 'bundle' && words[1]?.value === 'exec') {
    const command = from(text, words, 2);
    return command ? { command, boundary: { kind: 'environment', via: 'bundle exec' } } : null;
  }
  if ((head === 'direnv' || head === 'mise') && words[1]?.value === 'exec') {
    let at = 2;
    if (head === 'direnv' && words[at]) at++; // directory
    if (words[at]?.value === '--') at++;
    const command = from(text, words, at);
    return command ? { command, boundary: { kind: 'environment', via: `${head} exec` } } : null;
  }
  if (head === 'nix' && words[1]?.value === 'develop') {
    const marker = words.findIndex((word, at) => at > 1 && (word.value === '-c' || word.value === '--command'));
    const command = marker < 0 ? null : from(text, words, marker + 1);
    return command ? { command, boundary: { kind: 'environment', via: 'nix develop' } } : null;
  }
  if (head === 'rtk' && words[1]?.value === 'proxy') {
    const command = from(text, words, 2);
    return command ? { command, boundary: { kind: 'proxy', via: 'rtk proxy' } } : null;
  }
  return null;
}

function peel(text: string, inherited: CommandBoundary[] = []): SemanticCommand {
  let command = text.trim();
  const boundaries = [...inherited];
  for (let depth = 0; depth < MOST_DEPTH; depth++) {
    const inner = directInner(command, shellWords(command));
    if (!inner || inner.command.trim() === command) {
      return { command, boundaries, confidence: boundaries.length ? 'parsed' : 'schema' };
    }
    boundaries.push(inner.boundary);
    command = inner.command.trim();
  }
  return { command, boundaries, confidence: 'opaque' };
}

/** Normalize one known command payload. Unknown/dynamic payloads stay opaque. */
export function normalizeCommands(raw: string | readonly string[]): NormalizedCommands {
  if (Array.isArray(raw)) {
    if (!raw.length || raw.some((part) => typeof part !== 'string')) return { raw, commands: [], status: 'opaque' };
    const command = raw.map(shellArg).join(' ');
    const head = basename(raw[0]!);
    if (SHELLS.has(head)) {
      const flag = shellCommandAt(raw.map((value) => ({ value }))) - 1;
      if (flag >= 0 && raw[flag + 1]) {
        const semantic = peel(raw[flag + 1]!, [{ kind: 'shell', via: head }]);
        return { raw, commands: [semantic], status: semantic.confidence === 'opaque' ? 'partial' : 'complete' };
      }
    }
    return { raw, commands: [{ command, boundaries: [], confidence: 'schema' }], status: 'complete' };
  }

  const text = String(raw).trim();
  if (!text) return { raw, commands: [], status: 'opaque' };
  const command = peel(text);
  return { raw, commands: [command], status: command.confidence === 'opaque' ? 'partial' : 'complete' };
}
