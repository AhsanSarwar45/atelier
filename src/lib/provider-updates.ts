"use client";

/**
 * The one reading of the provider CLIs' updates.
 *
 * The notice and Dependencies settings both offer the updates and both draw
 * how they are going. They read one copy, so they cannot disagree. The server
 * says which CLIs there are and what they are called; nothing here knows one
 * provider from another.
 */

import { useCallback, useEffect, useSyncExternalStore } from "react";

import * as api from "@/lib/api";
import { onChanges } from "@/workbench/live-wire";
import { onTheComputer } from "@/workbench/root-access/passkey";

export type { ProviderUpdate } from "@/lib/api";

/** While an update runs, how often its state is read. */
const RUNNING_MS = 1_000;
/** Otherwise, how often a new version is looked for. */
const CHECK_MS = 3600_000;

interface State {
  rows: api.ProviderUpdate[];
  checking: boolean;
  /** The last check failed, so the rows may be out of date. */
  failed: boolean;
  /** Why the server refused a button press, for each provider. */
  refused: Record<string, string>;
  /** Providers whose update this window has seen running. */
  followed: Record<string, true>;
}

const EMPTY: State = { rows: [], checking: false, failed: false, refused: {}, followed: {} };

let state = EMPTY;
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setTimeout> | null = null;
let stopHearing: (() => void) | null = null;
/** Goes up with each read and each write, so an answer older than either is dropped. */
let asked = 0;

function set(next: Partial<State>): void {
  state = { ...state, ...next };
  for (const listener of Array.from(listeners)) listener();
}

const running = (row: api.ProviderUpdate) => row.run.phase === "running";

function schedule(): void {
  if (timer !== null) clearTimeout(timer);
  timer = null;
  if (listeners.size === 0) return;
  timer = setTimeout(() => void load(), state.rows.some(running) ? RUNNING_MS : CHECK_MS);
}

async function load(refresh = false): Promise<void> {
  const mine = ++asked;
  if (refresh) set({ checking: true });
  try {
    const rows = await api.providerUpdates.list(refresh);
    if (mine !== asked || listeners.size === 0) return;
    const followed = { ...state.followed };
    for (const row of rows) if (running(row)) followed[row.provider] = true;
    set({ rows, followed, failed: false, checking: false });
  } catch {
    if (mine !== asked || listeners.size === 0) return;
    set({ failed: true, checking: false });
  }
  schedule();
}

function change(provider: string, next: Partial<api.ProviderUpdate>): void {
  asked += 1;
  const refused = { ...state.refused };
  delete refused[provider];
  set({ refused, checking: false, rows: state.rows.map((row) => (row.provider === provider ? { ...row, ...next } : row)) });
}

function refuse(provider: string, why: unknown): void {
  if (listeners.size === 0) return;
  const reason = why instanceof Error && why.message ? why.message : "Couldn't reach the server. Try again.";
  set({ refused: { ...state.refused, [provider]: reason } });
}

async function start(provider: string): Promise<void> {
  // Drawn as running at once, or an unchanged button invites a second press.
  change(provider, { run: { phase: "running", version: null, failed: null } });
  set({ followed: { ...state.followed, [provider]: true } });
  try {
    await api.providerUpdates.start(provider);
  } catch (why) {
    refuse(provider, why);
  }
  if (listeners.size > 0) await load();
}

async function skip(provider: string, version: string | null): Promise<void> {
  try {
    await api.providerUpdates.skip(provider, version);
    change(provider, { skippedVersion: version });
  } catch (why) {
    refuse(provider, why);
  }
  schedule();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  // A CLI can be updated from another window or a terminal. The server names
  // its provider then, and the update is no longer offered here.
  stopHearing ??= onChanges((said) => {
    if (said.reset || said.changed?.some((change) => change.kind === "models")) void load();
  });
  return () => {
    listeners.delete(listener);
    if (listeners.size > 0) return;
    if (timer !== null) clearTimeout(timer);
    timer = null;
    stopHearing?.();
    stopHearing = null;
    asked += 1;
    state = EMPTY;
  };
}

export function useProviderUpdates() {
  const now = useSyncExternalStore(subscribe, () => state, () => EMPTY);
  useEffect(() => {
    void load();
  }, []);
  /** Look for new versions now, past the hour the server keeps them for. */
  const check = useCallback(() => load(true), []);
  /** Read the installed versions again. */
  const reload = useCallback(() => load(), []);
  return { ...now, start, skip, check, reload };
}

/** Whether a version is waiting that the user has not skipped. */
export function isOffered(row: api.ProviderUpdate): boolean {
  return row.updateAvailable && row.latest !== null && row.latest !== row.skippedVersion;
}

/** What a running update waits for, if anything: the password window opens on
 *  the computer Atelier runs on, which may not be the one in use. */
export function waitsFor(row: api.ProviderUpdate): string | null {
  if (!running(row) || !row.run.waitingForPassword) return null;
  return onTheComputer()
    ? "Waiting for your password in the system window"
    : "Waiting for your password on the computer Atelier runs on";
}
