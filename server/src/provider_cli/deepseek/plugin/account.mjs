// Signing in to DeepSeek and out of it, in a terminal that `signin.rs` reads.
// The words printed here are the ones it looks for.

import { mkdir, rm, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';

import { kept, load, wait, words } from './dsh.mjs';
import { apiKey } from './models.mjs';

const API = process.env.ATELIER_DEEPSEEK_SERVER ?? 'https://api.deepseek.com';
/** The server for the models, when the user has one of their own. dsh takes it from the account's `.env` too. */
const MODELS = process.env.DEEPSEEK_BASE_URL || API;
const CALLBACK = '/oauth/callback';
/** How long signing out waits for DeepSeek to hear of it, in milliseconds. */
const GOODBYE = 5000;
/** Why a sign-in failed, by dsh's code for it. */
const FAILED = {
  'no-response': 'DeepSeek could not be reached. Check the network connection.',
  network: 'DeepSeek answered with an error. Try again later.',
  storage: 'The sign-in could not be saved.',
};
const CLIENT = {
  version: '1',
  locale: 'en',
  timezoneOffsetSeconds: -60 * new Date().getTimezoneOffset(),
};

/** Whether the last line is a prompt. It stays open, which tells `signin.rs` that something is waited for. */
let open = false;

function print(text, prompts) {
  process.stdout.write(`${open ? '\n' : ''}${text}${prompts ? ' ' : '\n'}`);
  open = prompts;
}

const say = (text) => print(text, false);
const ask = (text) => print(text, true);

/** One line from the terminal, which does not repeat it. */
function lines() {
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding('utf8');
  const typed = [];
  const waiting = [];
  let line = '';
  process.stdin.on('data', (text) => {
    for (const letter of text) {
      if (letter === '\u0003') process.exit(1);
      if (letter === '\r' || letter === '\n') {
        if (line) (waiting.shift() ?? ((one) => typed.push(one)))(line.trim());
        line = '';
      } else if (letter === '\u007f') line = line.slice(0, -1);
      else line += letter;
    }
  });
  return () => (typed.length ? Promise.resolve(typed.shift()) : new Promise((done) => waiting.push(done)));
}

const signedIn = async (ctx) => (await ctx.deepseekAccount.getState()).status === 'credential-stored';

/** Whose account it is. dsh keeps only the token, and `signin.rs` shows this. */
async function remember(who) {
  const file = kept('account.json');
  await mkdir(dirname(file), { recursive: true, mode: 0o700 });
  await writeFile(file, JSON.stringify({ who }), { mode: 0o600 });
}

const forget = () => rm(kept('account.json'), { force: true });

const host = (address) => (URL.canParse(address) ? new URL(address).host : undefined);

/**
 * Why DeepSeek does not take the key, or nothing when it does. A key with no money left is still valid.
 * The key of another server is not DeepSeek's to see, so it is kept as it is.
 */
async function refused(key) {
  if (host(MODELS) !== host(API)) return undefined;
  let answer;
  try {
    answer = await fetch(`${API}/user/balance`, {
      headers: { authorization: `Bearer ${key}` },
      signal: AbortSignal.timeout(20_000),
    });
  } catch (error) {
    return `DeepSeek could not be reached: ${words(error.cause ?? error)}`;
  }
  if (answer.status === 401) return 'This API key is not valid.';
  return answer.ok || answer.status === 402 ? undefined : `DeepSeek answered with an error (${answer.status}).`;
}

async function withKey(ctx, next) {
  for (;;) {
    ask('Paste your API key:');
    const key = await next();
    const why = await refused(key);
    if (!why) {
      await ctx.credentials.set(apiKey, key);
      if (await signedIn(ctx)) await leave(ctx);
      await forget();
      return;
    }
    say(why);
  }
}

/** Take the address the sign-in page ended on, when that page is on another device. */
async function finish(address, own) {
  let url;
  try {
    url = new URL(address);
  } catch {
    return 'This is not an address.';
  }
  if (url.pathname !== CALLBACK) return 'This is not the address that the sign-in page ended on.';
  const answer = await fetch(`${own}${url.pathname}${url.search}`, { redirect: 'manual' }).catch(() => undefined);
  return answer && answer.status < 400 ? undefined : 'DeepSeek did not accept this address. Open the sign-in page again.';
}

async function withBrowser(ctx, next) {
  // The user reads this terminal, and dsh prints its failed requests there as objects.
  console.error = () => {};
  const { default: WebServer } = await load('@deepseek-ai/dsh-host-webserver');
  await ctx.plugin(WebServer, { host: '127.0.0.1', port: 0 });
  let server;
  while (!(server = ctx.get('webServer'))?.port) await wait(10);
  const own = `http://127.0.0.1:${server.port}`;
  const account = ctx.deepseekAccount;
  await account.startSignIn(CLIENT, own, 'web');

  let shown = false;
  const paste = async () => {
    for (;;) {
      ask('If that page is on another device, paste the address it ended on:');
      const why = await finish(await next(), own);
      if (!why) return;
      say(why);
    }
  };
  for (;;) {
    const { attempt } = await account.getState();
    if (attempt?.authorizeUrl && !shown) {
      shown = true;
      say(`Open this page to sign in:\n${attempt.authorizeUrl}`);
      void paste();
    }
    if (attempt?.phase === 'succeeded') break;
    if (attempt?.phase === 'expired') throw new Error('The sign-in page expired. Sign in again.');
    if (attempt?.phase === 'failed' || attempt?.phase === 'cancelled') {
      throw new Error(FAILED[attempt.errorCode] ?? 'DeepSeek did not sign you in.');
    }
    await wait(200);
  }
  const profile = await account.getProfile(CLIENT).catch(() => undefined);
  // dsh drops a sign-in that DeepSeek does not accept.
  if (!(await signedIn(ctx))) throw new Error('DeepSeek did not accept the sign-in. Sign in again.');
  await remember(profile?.value?.contact ?? profile?.value?.name ?? null);
  await ctx.credentials.unset(apiKey);
}

export async function signIn(ctx) {
  const next = lines();
  say('How do you want to sign in?\n  1. DeepSeek account\n  2. API key');
  let way = await next();
  while (way !== '1' && way !== '2') {
    say('Answer 1 or 2.');
    way = await next();
  }
  try {
    await (way === '1' ? withBrowser : withKey)(ctx, next);
  } catch (error) {
    // What went wrong is printed on a line of its own, not after the prompt.
    if (open) process.stdout.write('\n');
    throw error;
  }
  say('Signed in.');
}

/** Sign the DeepSeek account out. dsh tells DeepSeek without waiting, so the program stays for that. */
async function leave(ctx) {
  const usual = globalThis.fetch;
  let calls = 0;
  globalThis.fetch = (...request) => {
    calls += 1;
    return usual(...request).finally(() => {
      calls -= 1;
    });
  };
  await ctx.deepseekAccount.signOut(CLIENT);
  await wait(50);
  for (let left = GOODBYE; calls && left > 0; left -= 50) await wait(50);
  globalThis.fetch = usual;
}

export async function signOut(ctx) {
  await ctx.credentials.unset(apiKey);
  if (await signedIn(ctx)) await leave(ctx);
  await forget();
}
