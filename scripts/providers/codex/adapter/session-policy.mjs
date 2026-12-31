// Pass Atelier's session policy on as the developer instructions of a thread,
// and what else it sets for one thread on top of the user's files.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

function sourceFiles(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap(entry => {
    const path = join(directory, entry.name);
    return entry.isDirectory() ? sourceFiles(path) : [path];
  });
}

/** Added to the end of the session's module. */
const withAtelierConfig = `
function withAtelierConfig(meta: unknown) {
    const atelier = (meta as { atelier?: { sessionPolicy?: unknown; config?: unknown } } | undefined)?.atelier;
    const isTable = (value: unknown): value is Record<string, any> => typeof value === 'object' && value !== null && !Array.isArray(value);
    const merged = (one: unknown, other: unknown): any =>
        isTable(one) && isTable(other)
            ? Object.entries(other).reduce((whole, [key, value]) => ({ ...whole, [key]: merged(whole[key], value) }), one)
            : other;
    return <T extends object>(config: T): T => ({
        ...(isTable(atelier?.config) ? merged(config, atelier.config) : config),
        ...(typeof atelier?.sessionPolicy === 'string' ? { developer_instructions: atelier.sessionPolicy } : {}),
    });
}
`;

export function patchSessionPolicy(source) {
  const candidates = sourceFiles(join(source, 'src')).filter(path => path.endsWith('.ts'));
  const sessionFile = candidates.find(path => {
    const code = readFileSync(path, 'utf8');
    return code.includes('async newSession(request') && code.includes('this.codexClient.threadStart');
  });
  if (!sessionFile) {
    throw new Error('codex-acp session implementation changed; audit the pinned policy patch');
  }
  let code = readFileSync(sessionFile, 'utf8');
  const roots = 'const additionalDirectories = readAdditionalDirectories(request.cwd, request.additionalDirectories, request._meta);';
  const policy = `${roots}\n        const atelierConfig = withAtelierConfig(request._meta);`;
  const rootCount = code.split(roots).length - 1;
  if (rootCount !== 4) {
    throw new Error(`codex-acp session root shape changed (${rootCount}); audit the pinned policy patch`);
  }
  code = code.split(roots).join(policy);

  const configurations = [
    'config: await this.createSessionConfig(request.cwd, additionalDirectories, request.mcpServers ?? []),',
    'config: await this.createSessionConfig(request.cwd, additionalDirectories, request.mcpServers),',
  ];
  let configurationCount = 0;
  for (const configuration of configurations) {
    const count = code.split(configuration).length - 1;
    configurationCount += count;
    const call = configuration.slice('config: '.length, -1);
    const replacement = `config: atelierConfig(${call}),`;
    code = code.split(configuration).join(replacement);
  }
  if (configurationCount !== 3) {
    throw new Error(`codex-acp session config shape changed (${configurationCount}); audit the pinned policy patch`);
  }

  const forkConfiguration = `createSessionConfig: (cwd, directories, mcpServers) =>
                this.createSessionConfig(cwd, directories, mcpServers),`;
  if (code.split(forkConfiguration).length - 1 !== 1) {
    throw new Error('codex-acp fork config shape changed; audit the pinned policy patch');
  }
  code = code.replace(forkConfiguration, `createSessionConfig: async (cwd, directories, mcpServers) =>
                atelierConfig(await this.createSessionConfig(cwd, directories, mcpServers)),`);
  writeFileSync(sessionFile, code + withAtelierConfig);
}
