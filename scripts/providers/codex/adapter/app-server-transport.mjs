// Run the app server over stdio as a child process of Bun, with whole JSON-RPC 2.0 messages.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchAppServerTransport(source) {
  const connection = join(source, 'src', 'CodexJsonRpcConnection.ts');
  let code = readFileSync(connection, 'utf8');
  const importAnchor = 'import {spawn} from "node:child_process";';
  const launchAnchor = `        codex = process.platform === 'win32'
            ? spawn(\`"\${codexPath}" app-server\`, { shell: true, env: spawnEnv })
            : spawn(codexPath, ['app-server'], { env: spawnEnv });`;
  const loggedInput = `    const originalWrite = proc.stdin.write.bind(proc.stdin);
    proc.stdin.write = (chunk: any, encoding?: any, callback?: any): boolean => {
        logger.log(\`[IN] \${chunk.toString()}\`);
        return originalWrite(chunk, encoding, callback);
    };

`;
  if (code.split(importAnchor).length - 1 !== 1
      || code.split(launchAnchor).length - 1 !== 1
      || code.split(loggedInput).length - 1 !== 1) {
    throw new Error('codex-acp app-server launch shape changed; audit the pinned compatibility patch');
  }
  code = code.replace(importAnchor, `${importAnchor}
import {EventEmitter} from "node:events";
import {Readable, Writable} from "node:stream";`);
  code = code.replace(launchAnchor, `        // This source is compiled into Bun, while its upstream typecheck stays
        // intentionally Node-only and must not gain a shipped @types/bun dependency.
        // @ts-expect-error Bun is the executable runtime supplied by the build target.
        const subprocess = Bun.spawn([codexPath, 'app-server', '--stdio'], {
            env: spawnEnv, stdin: 'pipe', stdout: 'pipe', stderr: 'pipe',
        });
        const events = new EventEmitter();
        const stdin = new Writable({
            write(chunk, _encoding, callback) {
                try { subprocess.stdin.write(chunk); subprocess.stdin.flush(); callback(); }
                catch (error) { callback(error as Error); }
            },
            final(callback) { subprocess.stdin.end(); callback(); },
        });
        const child = Object.assign(events, {
            stdin,
            stdout: Readable.fromWeb(subprocess.stdout),
            stderr: Readable.fromWeb(subprocess.stderr),
            killed: false,
            kill(signal?: NodeJS.Signals) {
                child.killed = true;
                subprocess.kill(signal);
                return true;
            },
        });
        void subprocess.exited.then((code: number) => events.emit('exit', code, null));
        codex = child as unknown as ChildProcessWithoutNullStreams;`);
  code = code.replace(loggedInput, '');
  writeFileSync(connection, code);

  const framing = join(source, 'src', 'StdUtils.ts');
  code = readFileSync(framing, 'utf8');
  const stripping = `                if (msg && typeof msg === 'object') {
                    // remove jsonrpc for the server
                    msg = {...msg};
                    delete (msg as any).jsonrpc;
                }
`;
  if (!code.includes(stripping)) {
    throw new Error('codex-acp JSON-RPC framing changed; audit the pinned compatibility patch');
  }
  writeFileSync(framing, code.replace(stripping, ''));
}
