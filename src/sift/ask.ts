/** One request to Atelier's server about Sift, and why it was refused. */
import { request } from '@/lib/api';

/** Asking a video site takes up to 40 seconds: Sift tries it in several ways. */
const DEADLINE = 60_000;

export class Refused extends Error {
  constructor(message: string, readonly code: string, readonly status: number) {
    super(message);
  }
}

/** The error's text, for a person. */
export const why = (error: unknown): string => (error instanceof Error ? error.message : String(error));

export async function ask<T>(method: string, path: string, body?: unknown, signal?: AbortSignal, deadlineMs = DEADLINE): Promise<T> {
  const answer = await request(path, {
    method,
    signal,
    deadlineMs,
    ...(body !== undefined && { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }),
  }).catch((error: unknown) => {
    if (signal?.aborted) throw error;
    throw new Refused('Atelier’s server does not answer.', 'unreachable', 0);
  });
  const text = await answer.text();
  let value: unknown = null;
  try {
    value = text ? JSON.parse(text) : null;
  } catch {
    // A proxy's page or a cut answer; the status says enough.
  }
  if (answer.ok) return value as T;
  const said = (value ?? {}) as { error?: string; code?: string };
  throw new Refused(said.error ?? `Request failed with status ${answer.status}.`, said.code ?? 'failed', answer.status);
}
