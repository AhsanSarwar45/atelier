/**
 * How much of the plan is spent.
 *
 * Distinct from `context-window.ts`, which asks how full ONE conversation is.
 * This asks the other question a reader has while an agent works: how much of
 * the account's own usage limits has already gone (bw-malh).
 *
 * The figure is the ACCOUNT'S, not this chat's: every chat on the machine
 * spends the same usage limit, and so every chat shows the same number. It is
 * therefore read by the server alone, on a beat of its own, and said down the
 * one stream every page already holds, as a `usage` frame that belongs to no
 * session, so a chat nobody is typing in shows what the account has spent
 * elsewhere (bw-dmoe).
 *
 * How many limits there are, how long each lasts and what it is called differ
 * by provider. The server names every one of them, and nothing here may count
 * on a particular one.
 */

/* ------------------------------------------------------------------ *
 * What the app draws.
 * ------------------------------------------------------------------ */

/** How much trouble a window is in. Drives one colour and nothing else. */
export type Severity = 'normal' | 'warning' | 'critical';

/** One usage limit: how much of it has been used, and when it comes back. */
export interface PlanWindow {
  /** Stable across reads, so a list of them can be keyed. */
  key: string;
  /** What it is called on screen. */
  label: string;
  /** Its short name on a chat's top line. One without it is drawn in the panel only. */
  chip?: string | null;
  /** How long it lasts, when it has a fixed length. */
  spanSeconds?: number | null;
  /** 0–100, or null when the server declines to say. */
  percent: number | null;
  /** ISO 8601, or null when this window does not reset on a clock. */
  resetsAt: string | null;
  severity: Severity;
}

/** Credit spending past the plan, when the account has it switched on. */
export interface PlanCredits {
  enabled: boolean;
  percent: number | null;
  /** Both in whole currency units. */
  used: number | null;
  limit: number | null;
  currency: string | null;
  /** How many are left, where they are counted and not spent as money. */
  remaining: number | null;
}

/** Money an account that is paid in advance has left. */
export interface Balance {
  left: number;
  /** ISO 4217, such as `USD`. */
  currency: string;
}

/** What the machine's own record says the spend went on. */
export interface Driving {
  /** `day` is the last 24 hours; `week` the last seven days. */
  span: 'day' | 'week';
  requests: number;
  sessions: number;
  /** Overlapping characteristics — these do not sum to 100. */
  traits: { key: string; label: string; detail?: string; pct: number }[];
  agents: { name: string; pct: number }[];
  skills: { name: string; pct: number }[];
  plugins: { name: string; pct: number }[];
  servers: { name: string; pct: number }[];
}

/**
 * One usage reset: a usage limit that resets the current limit windows early.
 *
 * Each provider has its own name for one. The server reads them all into this
 * one shape (server/src/provider_cli/usage.rs).
 */
export interface PlanReset {
  /** The provider's own id, handed back unchanged when the reset is used. */
  id: string;
  title: string;
  detail: string | null;
  /** ISO 8601. */
  grantedAt: string | null;
  /** ISO 8601, or null when it never expires. */
  expiresAt: string | null;
  /** Whether it can be used now. */
  usable: boolean;
  /** Uses left in this reset, when one reset can be used more than once. */
  left: number | null;
  /** The windows it resets, as `PlanWindow.key` values. Empty when unknown. */
  clears: string[];
}

/** Every usage reset an account holds. */
export interface PlanResets {
  /** How many the account holds. Can exceed `items` when the provider lists only some. */
  available: number;
  items: PlanReset[];
  /** Why none of them can be used right now, when the provider says. */
  blocked: string | null;
}

/** What happened when a reset was used. */
export interface ResetOutcome {
  outcome: 'reset' | 'nothing_to_reset' | 'no_reset' | 'already_used' | 'cooldown' | 'unavailable' | 'unconfirmed';
  message: string;
}

/** All plan usage, as the app holds it. */
export interface PlanUsage {
  /**
   * False where there is nothing to read, as on a cloud account. Everything below is then empty, and the app draws no chip
   * rather than a zero, because a zero there reads as "nothing spent".
   */
  available: boolean;
  /** The plan's name, in the provider's own word. */
  plan: string | null;
  /** Every limit of the account, in the order the provider lists them. */
  windows: PlanWindow[];
  credits: PlanCredits | null;
  /** One for each currency, on an account that is paid in advance. */
  balances: Balance[];
  /** The page where the user adds money to the balance. */
  topUp?: string;
  driving: Driving[];
  /** Usage resets the account holds, or null when the provider did not say. */
  resets: PlanResets | null;
  /** When this was read, ISO 8601. */
  at: string;
}

/** Nothing known — what the app holds before the first answer, and after a failed one. */
export const NOTHING_KNOWN: PlanUsage = {
  available: false,
  plan: null,
  windows: [],
  credits: null,
  balances: [],
  driving: [],
  resets: null,
  at: '',
};

/* ------------------------------------------------------------------ *
 * Saying it.
 * ------------------------------------------------------------------ */

/** `67%`, or a dash when the server declined to say. */
export function percentReads(percent: number | null): string {
  return percent === null ? '—' : `${Math.round(percent)}%`;
}

/** A whole-unit amount as money: `$24.33`, or `24.33` with no known currency. */
export function moneyReads(amount: number, currency: string | null): string {
  if (currency) {
    try {
      return new Intl.NumberFormat('en-US', { style: 'currency', currency }).format(amount);
    } catch {
      // An unknown currency code falls through to the plain number.
    }
  }
  return amount.toFixed(2);
}

/** A balance as money: `$12.50`. */
export function balanceReads({ left, currency }: Balance): string {
  return moneyReads(left, currency);
}

/** Only an empty balance stops an answer. */
export function balanceSeverity({ left }: Balance): Severity {
  return left > 0 ? 'normal' : 'critical';
}

/** What is known of the credits: `Off`, `20% used · $4.00 of $20.00`, `1,234 left`. */
export function creditsRead({ enabled, percent, used, limit, currency, remaining }: PlanCredits): string {
  const parts = [
    enabled ? percent !== null && `${percentReads(percent)} used` : 'Off',
    enabled && limit !== null && `${moneyReads(used ?? 0, currency)} of ${moneyReads(limit, currency)}`,
    remaining !== null && `${remaining.toLocaleString('en-US')} left`,
  ].filter(Boolean);
  return parts.join(' · ') || 'Available';
}

/**
 * The clock time a window comes back, in the user's own zone: `14:50`.
 *
 * `timeZone` exists for the tests, which cannot assert a local time without
 * naming one. Left off everywhere else, so the user sees their own clock.
 */
export function clockReads(iso: string | null, timeZone?: string): string | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  return new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit', hour12: false, timeZone }).format(at);
}

/**
 * How long until it comes back: `2h 14m`, `9m`, `5d 3h`.
 *
 * Rounded down and never below a minute, because a countdown that says "0m"
 * for the last sixty seconds reads as a stuck clock.
 */
export function untilReads(iso: string | null, now: Date): string | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  const minutes = Math.floor((at.getTime() - now.getTime()) / 60_000);
  if (minutes <= 0) return 'under a minute';
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
  const days = Math.floor(hours / 24);
  return hours % 24 ? `${days}d ${hours % 24}h` : `${days}d`;
}

const DAY_SECONDS = 86_400;

/**
 * The chip's own words: `5h 67% · resets 14:50`, or `wk 18%`.
 *
 * Named, because two bare percentages side by side say which is which to
 * nobody (bw-malh.5). The percentage before the time, because it is the
 * question being asked. Only a window of a day or less says when it resets: a
 * longer one comes back in days, which nobody reads off a status line.
 */
export function chipReads(w: PlanWindow, timeZone?: string): string {
  const said = `${w.chip ?? w.label} ${percentReads(w.percent)}`;
  const clock = w.spanSeconds && w.spanSeconds <= DAY_SECONDS ? clockReads(w.resetsAt, timeZone) : null;
  return clock ? `${said} · resets ${clock}` : said;
}

/**
 * The windows on a chat's top line: those the provider gave a short name. A
 * provider that named none still gets the one closest to its limit, because the
 * chip is the only way into the panel.
 */
export function chipWindows(windows: PlanWindow[]): PlanWindow[] {
  const named = windows.filter((w) => w.chip);
  if (named.length) return named;
  const [fullest] = [...windows].sort((a, b) => (b.percent ?? -1) - (a.percent ?? -1));
  return fullest ? [fullest] : [];
}

/** A label inside a sentence: `this week`, and `API key` as it is. */
export function inSentence(label: string): string {
  return label.replace(/^\p{Lu}(?!\p{Lu})/u, (first) => first.toLowerCase());
}

/**
 * The limits a reset resets, in words: `limits for this session and this week`.
 *
 * Just `usage limits` when the provider does not say which.
 */
export function clearsReads(clears: string[], windows: PlanWindow[]): string {
  const names = clears.flatMap((key) => windows.find((w) => w.key === key)?.label ?? []).map(inSentence);
  return names.length ? `${names.length > 1 ? 'limits' : 'limit'} for ${names.join(' and ')}` : 'usage limits';
}

/**
 * When a reset expires, as a date and time in the user's own zone:
 * `22 Oct, 16:00`. Null when it never expires.
 */
export function expiryReads(iso: string | null, timeZone?: string): string | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  return new Intl.DateTimeFormat('en-GB', {
    day: 'numeric',
    month: 'short',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
    timeZone,
  }).format(at);
}

/** The whole sentence, for the chip's tooltip and the panel's own lines. */
export function windowReads(w: PlanWindow, now: Date, timeZone?: string): string {
  const clock = clockReads(w.resetsAt, timeZone);
  const until = untilReads(w.resetsAt, now);
  const spent = w.percent === null ? 'Usage not reported' : `${percentReads(w.percent)} of this window used`;
  if (!clock) return spent;
  return `${spent} — resets ${clock}${until ? ` (in ${until})` : ''}`;
}
