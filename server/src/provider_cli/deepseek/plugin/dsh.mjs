// The modules of DeepSeek Harness that Atelier's plugin uses, loaded from the
// program itself, so that both work with the same instances.

import { createRequire } from 'node:module';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const program = createRequire(process.pkg.entrypoint);
export const load = (name) => import(pathToFileURL(program.resolve(name)).href);

export const { installModelSelection } = await load('@deepseek-ai/dsh-agent');
export const { createUserMessage } = await load('@deepseek-ai/dsh-llm');
export const { credentialRef } = await load('@deepseek-ai/dsh-credentials');
export const { setSandboxMode } = await load('@deepseek-ai/dsh-sandbox-policy');
export const { UserQuestionError } = await load('@deepseek-ai/dsh-user-questions');
export const McpClient = await load('@deepseek-ai/dsh-mcp-client');

/** The account's folder. */
export const home = process.env.DSH_HOME || join(homedir(), '.dsh');
/** What Atelier keeps in it. `mcp.rs`, `rules.rs` and `signin.rs` use the same names. */
export const kept = (name) => join(home, 'atelier', name);

export const wait = (ms) => new Promise((done) => setTimeout(done, ms));
export const words = (error) => error?.message ?? String(error);
/** Why DeepSeek did not answer: dsh's code for it, then its words. `failure.rs` reads both. */
export const coded = (error) => (typeof error?.code === 'string' ? `${error.code}: ${words(error)}` : words(error));

/** An agent. The part that makes them is ready a few moments after the plugins load. */
export async function ready(make) {
  for (let left = 1000; ; left -= 1) {
    try {
      return await make();
    } catch (error) {
      if (!left || !words(error).includes('no agent factory registered')) throw error;
      await wait(10);
    }
  }
}

/** A mistake of this plugin's own, for Atelier's log. dsh would drop it. */
export const report = (error) => void process.stderr.write(`${error?.stack ?? error}\n`);
