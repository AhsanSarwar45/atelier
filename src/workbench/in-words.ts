/**
 * A name off the wire, made readable, for when nobody wrote its words.
 *
 * A provider invents settings, states and levels between our releases, and the
 * choice then is between printing `someSetting` at a reader and printing
 * nothing at all. This is the third way: the same word with its seams opened
 * up. It is a fallback and never a substitute for the words the provider's
 * adapter sends.
 */
export function inWords(wire: string): string {
  const opened = wire
    .replace(/[_-]+/g, ' ')
    .replace(/([a-z\d])([A-Z])/g, '$1 $2')
    .trim()
    .toLowerCase();
  return opened ? opened[0].toUpperCase() + opened.slice(1) : wire;
}

/**
 * A level whose wire spelling is not a word, and what to say instead.
 *
 * `xhigh` is the only one so far. Left to the general rule it came out as
 * `Xhigh`, which was drawn in the picker and again in the status badge
 * (bw-uxzk.1).
 */
const EFFORT_WORDS: Record<string, string> = { xhigh: 'Extra high' };

/**
 * What a reasoning level is called on screen.
 *
 * Every provider names its levels through here, and the badge falls back to
 * it, so a level is never called two things in one window — and a level no
 * provider has announced yet still arrives as words rather than as whatever
 * the wire spells it.
 */
export function effortInWords(wire: string): string {
  return EFFORT_WORDS[wire] ?? inWords(wire);
}
