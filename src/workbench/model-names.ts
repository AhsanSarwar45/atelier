/**
 * What a model is called, wherever a model is named.
 *
 * A provider announces its models with a name each, and a chat read off its own
 * record has only the id. How a maker writes its ids is that maker's fact, so
 * the server sends it (`makers` of `providers.list`) and this file only applies
 * it. An id of a maker nobody described keeps the name it was announced with.
 */
import { inWords } from '@/workbench/in-words';
import { modelRow } from '@/workbench/model-rows';
import { PROVIDER_DEFAULT_MODEL, type ModelChoice } from '@/workbench/protocol';
import type { ModelMaker } from '@/workbench/provider-list';

/**
 * The provider's own recommendation, which is also what a chat nobody has
 * pinned a model to runs. Not "Default": the default is the starred row, and
 * that can be another one.
 */
export const PROVIDER_DEFAULT_LABEL = 'Recommended model';

/** What a build tag in brackets means, written out. */
const BUILD_NAME: Record<string, string> = {
  '1m': '1M context',
};

const NUMBER = /^\d+(\.\d+)*$/;

/** The id a maker wrote, without the runtime or the account it is reached through. */
function bare(model: string | null | undefined): string {
  return (model ?? '').toLowerCase().split('::').at(-1)!.split('/').at(-1)!;
}

/** `abc` starts `abc-5` and `abc5`, and not `abcx`; `a3` does not start `a30`. */
function startsWith(id: string, word: string): boolean {
  if (!id.startsWith(word)) return false;
  const next = id[word.length] ?? '';
  return !/[a-z]/.test(next) && !(/\d$/.test(word) && /\d/.test(next));
}

/** Who made a model, from its family, its publisher or its id. Unknown stays unknown. */
export function makerOf(makers: ModelMaker[], ...said: (string | null | undefined)[]): ModelMaker | undefined {
  for (const each of said) {
    const id = bare(each);
    const maker = id && makers.find((entry) => entry.id === id || entry.starts.some((word) => startsWith(id, word)));
    if (maker) return maker;
  }
  return undefined;
}

/** An id taken apart: its words without date and channel, and its build tag. */
function parts(id: string): { words: string[]; build: string | null } {
  const build = /\[([^\]]+)\]$/.exec(id)?.[1] ?? null;
  const words = id
    .replace(/\[[^\]]*\]$/, '')
    .replace(/-\d{8}$/, '')
    .replace(/-(latest|v\d+)$/, '')
    .split('-');
  return { words, build };
}

/** The words of an id, past the one that says who made it. */
function saying(maker: ModelMaker | undefined, words: string[]): string[] {
  return words.length > 1 && words[0] === maker?.naming?.drop ? words.slice(1) : words;
}

/**
 * The one name for a model.
 *
 * `announced` is what the picker's list called it, where there is a list. It is
 * the answer for an id this cannot read, and for one with no version: the name
 * in the list says which version it is, and the id does not. It is NOT the
 * answer for an id this can read: a list may name a build by its id, and an id
 * is not a name.
 */
export function modelName(makers: ModelMaker[], wire: string | null, announced?: string | null): string | null {
  if (!wire) return null;
  const id = wire.toLowerCase();
  if (id === PROVIDER_DEFAULT_MODEL) return PROVIDER_DEFAULT_LABEL;

  const maker = wire.includes('::') ? undefined : makerOf(makers, id);
  const { words, build } = parts(id);
  const [first = '', ...rest] = saying(maker, words);
  const { kinds = [], words: spelled = {} } = maker?.naming ?? {};
  if (!maker?.naming || !(first in spelled || kinds.includes(first))) return announced || inWords(wire);

  // `4-5` is one version and not two, and the date has already come off.
  const version = rest.filter((word) => NUMBER.test(word)).join('.');
  const name = spelled[first] ?? inWords(first);
  if (!version && !build) return announced || name;
  const others = rest.filter((word) => !NUMBER.test(word)).join(' ');
  const tag = build ? ` (${BUILD_NAME[build] ?? build.toUpperCase()})` : '';
  return `${name}${version && ` ${version}`}${others && ` ${inWords(others)}`}${tag}`;
}

/**
 * The model's name as the picker beside it says it.
 *
 * The picker's list is the only place display names exist, and a chat begun in
 * a terminal has no picker list of its own. Both cases go through
 * {@link modelName}, which is what keeps the chip and the picker saying one thing.
 */
export function modelWords(makers: ModelMaker[], model: string | null, models: ModelChoice[]): string | null {
  if (!model) return null;
  return modelName(makers, model, modelRow(models, model)?.displayName);
}

/**
 * The one name a model is coloured by, whichever spelling arrived.
 *
 * The same model reaches a screen under several strings: the picker's short
 * name, the id it resolved to, and that id with a build tag. Hashing any of
 * those raw gave one model a different colour in each case (bw-ja9l.6).
 * So the maker, the build tag, the date and the version are taken off and what
 * is left is the kind of model.
 */
export function modelKey(makers: ModelMaker[], model: string): string {
  const id = model.toLowerCase();
  const maker = makerOf(makers, id);
  const words = saying(maker, parts(id).words);
  const kind = maker?.naming?.kinds.find((each) => words.includes(each));
  if (kind) return kind;
  return words.filter((word) => !NUMBER.test(word)).join('-') || id;
}
