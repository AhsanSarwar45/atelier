// JSON-RPC over stdin and stdout, one message to a line.

export const INVALID = -32602;
export const NO_METHOD = -32601;
export const INTERNAL = -32603;
/** The Agent Client Protocol's own codes: nobody is signed in, and there is no such conversation. */
export const SIGN_IN = -32000;
export const NOT_FOUND = -32002;

/** An answer that is an error. `data` goes to Atelier as it is. */
export class Refused extends Error {
  constructor(code, message, data) {
    super(message);
    this.code = code;
    this.data = data;
  }
}

/**
 * `answer(method, params)` answers a request and `told(method, params)` takes a
 * notification. `ended` resolves when Atelier closes the line.
 */
export function listen({ answer, told }) {
  const open = new Map();
  let last = 0;

  const write = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);

  async function reply(id, method, params) {
    try {
      write({ id, result: (await answer(method, params ?? {})) ?? {} });
    } catch (error) {
      const refused = error instanceof Refused;
      if (!refused) process.stderr.write(`${method}: ${error?.stack ?? error}\n`);
      write({
        id,
        error: {
          code: refused ? error.code : INTERNAL,
          message: error instanceof Error ? error.message : String(error),
          ...(refused && error.data ? { data: error.data } : {}),
        },
      });
    }
  }

  function read(text) {
    let message;
    try {
      message = JSON.parse(text);
    } catch {
      process.stderr.write('A line that is not JSON was ignored.\n');
      return;
    }
    if (message.method === undefined) {
      const settle = open.get(message.id);
      open.delete(message.id);
      settle?.(message);
    } else if (message.id === undefined) {
      told(message.method, message.params ?? {});
    } else {
      void reply(message.id, message.method, message.params);
    }
  }

  // Split on the byte: `readline` also ends a line at U+2028, which JSON
  // leaves as it is inside a string.
  let kept = [];
  process.stdin.on('data', (bytes) => {
    let from = 0;
    for (let at = bytes.indexOf(10); at >= 0; at = bytes.indexOf(10, from)) {
      kept.push(bytes.subarray(from, at));
      const text = Buffer.concat(kept).toString('utf8').trim();
      kept = [];
      from = at + 1;
      if (text) read(text);
    }
    if (from < bytes.length) kept.push(bytes.subarray(from));
  });
  const ended = new Promise((done) => {
    process.stdin.once('end', done);
    process.stdin.once('error', done);
    process.stdout.once('error', done);
    process.once('SIGTERM', done);
    process.once('SIGINT', done);
  });

  return {
    ended,
    notify: (method, params) => write({ method, params }),
    /** Ask Atelier. Resolves to undefined when `signal` ends the question. */
    request(method, params, signal) {
      return new Promise((resolve, reject) => {
        if (signal?.aborted) {
          resolve(undefined);
          return;
        }
        const id = `atelier-${(last += 1)}`;
        const stop = () => {
          open.delete(id);
          // Atelier closes the question. What it still answers is ignored.
          write({ method: '$/cancel_request', params: { requestId: id } });
          resolve(undefined);
        };
        signal?.addEventListener('abort', stop, { once: true });
        open.set(id, (message) => {
          signal?.removeEventListener('abort', stop);
          if (message.error) reject(new Error(message.error.message));
          else resolve(message.result);
        });
        write({ id, method, params });
      });
    },
  };
}
