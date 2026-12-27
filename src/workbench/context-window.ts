/**
 * How full the conversation is, as the chat says it.
 *
 * An agent's memory of its own job is finite, and the moment it fills the agent
 * compacts it — the session keeps running but forgets most of what it worked
 * out. A reader watching one work had no way to see that coming, so a chat
 * would quietly lose its thread mid-job with nothing on screen to explain it
 * (bw-4wcd.4). The server measures it; these are its words on the page.
 */

/**
 * The figure as it reads on the chat's own line: `128k/200k`.
 *
 * Rounded to whole thousands, because a number that moves in the hundreds on
 * every frame reads as noise and the question being asked is "how close am I".
 * A million-token window is said as `1M`: written in thousands it came out as
 * `1000k`, which is four digits nobody reads as a million (bw-3ug7.12).
 */
export function reads(used: number, window: number): string {
  return `${scaled(used)}/${scaled(window)}`;
}

/** Thousands up to a million, then millions to one decimal. */
function scaled(n: number): string {
  return n >= 1_000_000 ? `${Number((n / 1_000_000).toFixed(1))}M` : `${Math.round(n / 1000)}k`;
}

/** Past this much of the window, the agent is close to compacting. */
export const TIGHT = 0.8;
