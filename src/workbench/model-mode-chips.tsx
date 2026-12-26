/**
 * What a chat is running, on the line above it: the model, and how much it asks.
 *
 * Both were drawn as one run of grey text in the tool's own spelling — `claude ·
 * claude-opus-5 · permission mode: bypassPermissions` — an inch from a picker
 * that calls the same setting "Bypass permissions". The words are settled once, in
 * {@link PERMISSION_MODE}, and both the picker and this read them from there
 * (bw-ja9l.1).
 *
 * The mode carries a colour as well as a word, because it is the one thing on
 * this line that MUST be read: a chat that has quietly stopped asking before it
 * runs things is a trap, and grey text an inch long is how it hid. The model
 * takes a hue off its own name, the way every other chip the data colours does
 * (src/lib/hue.ts).
 *
 * This is the first thing on the line allowed to give way when the line runs
 * short, and the only one that can: both are named again on the message input
 * below, while every chip beside it is a number or a name that means nothing
 * half-drawn (bw-7ks.22.15).
 */
'use client';

import { Cloud, Cpu, Gauge, Shield, ShieldAlert, ShieldCheck, ShieldHalf, ShieldOff, Workflow } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Tooltip } from '@/components/ui/tooltip';
import { hueFor } from '@/lib/hue';
import { cn } from '@/lib/utils';
import { modelRow } from '@/workbench/model-rows';
import { PROVIDER_DEFAULT_MODEL, type ApiProvider, type CollaborationModeChoice, type EffortChoice, type ModelChoice } from '@/workbench/protocol';
import { effortInWords, inWords, PERMISSION_MODE, UNKNOWN_MODE_TONE } from '@/workbench/sdk-message-text';

/**
 * The endpoint a chat is talking to, drawn only when it is not the ordinary one.
 *
 * The agent reports this itself, and for nearly every chat the answer is the
 * plain Anthropic API — a chip saying so on every chat forever would be noise.
 * The chip exists for the other answer: a chat on Bedrock, on Vertex, or
 * pointed at a proxy is spending different money and answering to a different
 * account, and until this was read the screen said nothing about it at all
 * (bw-t26l.20).
 */
const ORDINARY_API = { apiType: 'anthropic', baseUrl: 'https://api.anthropic.com' };

export function endpointWords(providers: ApiProvider[]): { label: string; title: string } | null {
  const current = providers.find((provider) => provider.current)?.current;
  if (!current) return null;
  if (current.apiType === ORDINARY_API.apiType && current.baseUrl === ORDINARY_API.baseUrl) return null;
  if (current.apiType.toLowerCase() === 'openai') return null;
  // Its host, not the whole URL: a chip is a few characters wide and the rest
  // of the address is in the tooltip beside it.
  let host = current.baseUrl;
  try {
    host = new URL(current.baseUrl).host || current.baseUrl;
  } catch {
    // Not a URL the browser will parse. Then the string it sent is the answer.
  }
  return {
    label: current.apiType === ORDINARY_API.apiType ? host : inWords(current.apiType),
    title: `API — ${inWords(current.apiType)} at ${current.baseUrl}`,
  };
}

/**
 * The provider's own recommendation, which is also what a chat nobody has
 * pinned a model to runs. Not "Default": the default is the starred row, and
 * that can be another one.
 */
const PROVIDER_DEFAULT_LABEL = 'Recommended model';

/**
 * The one distance between two chips on the chat's status line.
 *
 * Exported because this group sits inside that line and must not space its own
 * two chips differently: it is a shrinking device, not a grouping the user is
 * meant to see. Written once so the two cannot drift (bw-ja9l.10).
 *
 * Four pixels, which is what the two limit chips at the right-hand end had
 * always used between themselves. At twelve the line read as a handful of
 * separate marks with the eye travelling between them, while that one pair sat
 * together and looked like the only thing on the line that belonged to
 * anything. Taking the pair's distance for the whole line settles it the other
 * way: the chips read as one row, and the pair stops being special (bw-r8iy.3).
 */
export const CHIP_GAP = 'gap-1';

/**
 * The families this app can name, spelled the way the terminal spells them.
 *
 * The terminal's own line reads `Opus 5 (1M context)`. Nothing else a reader
 * looks at should call that build anything else, and two places here did: this
 * chip ran the wire id through `inWords` and said `Claude opus 5[1m]`, while
 * the picker an inch below it printed `claude-opus-5[1m]` raw (bw-ja9l.11).
 */
const FAMILY_NAME: Record<string, string> = {
  opus: 'Opus',
  sonnet: 'Sonnet',
  haiku: 'Haiku',
  fable: 'Fable',
};

/** What a build tag in brackets means, written out. */
const BUILD_NAME: Record<string, string> = {
  '1m': '1M context',
};

/**
 * The one name for a model, wherever a model is named.
 *
 * `announced` is what the picker's list called it, where there is a list. It is
 * the answer for an id this cannot parse, and for a bare family key — `opus`
 * carries no version of its own and the list's `Opus 5` says more than `Opus`
 * would. It is NOT the answer for an id this CAN parse, which is the whole
 * correction: the list a chat announces names the long-context build
 * `claude-opus-5[1m]`, and that is an id and not a name.
 */
export function modelName(wire: string | null, announced?: string | null): string | null {
  if (!wire) return null;
  const id = wire.toLowerCase();
  if (id === PROVIDER_DEFAULT_MODEL) return PROVIDER_DEFAULT_LABEL;

  // Codex model ids are identifiers, not labels. Both the picker and the
  // status chip use this branch, so `gpt-5-3-codex` cannot be raw in one and
  // prettied in the other.
  const gpt = /^gpt-([0-9]+(?:[.-][0-9]+)*)(?:-(.*))?$/.exec(id);
  if (gpt) {
    const version = gpt[1]!.replaceAll('-', '.');
    const variant = gpt[2] ? ` ${inWords(gpt[2])}` : '';
    return `GPT ${version}${variant}`;
  }

  const build = /\[([^\]]+)\]$/.exec(id)?.[1] ?? null;
  const parts = id
    .replace(/\[[^\]]*\]$/, '')
    .replace(/^claude-/, '')
    .replace(/-\d{8}$/, '')
    .replace(/-(latest|v\d+)$/, '')
    .split('-');

  const family = FAMILY_NAME[parts[0]];
  if (!family) return announced || inWords(wire);

  // `4-5` is one version and not two, and the date has already come off above:
  // what is left after the family is the number a reader knows the model by.
  const version = parts.slice(1).filter((p) => /^\d+$/.test(p)).join('.');
  if (!version && !build) return announced || family;

  const tag = build ? ` (${BUILD_NAME[build] ?? build.toUpperCase()})` : '';
  return `${family}${version ? ` ${version}` : ''}${tag}`;
}

/**
 * The model's name as the picker beside it says it.
 *
 * The picker's list is the only place display names exist, and a chat begun in
 * a terminal has no picker list of its own — nothing is driving it, so nothing
 * announced one. Both cases go through {@link modelName}, which is what keeps
 * this chip and that picker saying one thing.
 */
export function modelWords(model: string | null, models: ModelChoice[]): string | null {
  if (!model) return null;
  return modelName(model, modelRow(models, model)?.displayName);
}

/**
 * The one name a model is coloured by, whichever spelling arrived.
 *
 * The same model reaches this line under three different strings. A chat this
 * app drives carries whatever the picker put in the store — `opus`. A chat read
 * off its own record carries the id the SDK resolved to — `claude-opus-5`, or
 * `claude-opus-5[1m]` for the long-context build. Hashing any of those raw gave
 * one model a different colour in each case, which is the whole of what
 * colouring by data is for (bw-ja9l.6).
 *
 * So the vendor, the build tag, the date and the version are taken off and what
 * is left is the family: `opus`, `sonnet`, `haiku`. Two builds of one model are
 * one colour and their two names are still on the chip, which is the right way
 * round — the colour is what a reader scans and the words are what a reader
 * reads.
 */
export function modelKey(model: string): string {
  if (/^gpt-[0-9]/i.test(model)) return model.toLowerCase().includes('codex') ? 'codex' : 'gpt';
  const family = model
    .toLowerCase()
    .replace(/^claude-/, '')
    .replace(/\[[^\]]*\]$/, '')
    .replace(/-\d{8}$/, '')
    .replace(/-(latest|v\d+)$/, '')
    .replace(/-\d+(-\d+)*$/, '');
  return family || model.toLowerCase();
}

/**
 * The mark on the mode chip, one shield per how much this chat still asks.
 *
 * The mode is the one thing on this line that MUST be read, and it was the only
 * coloured chip with nothing but words in it. A shield that is whole, half or
 * struck through says the same thing the words do, before they are read
 * (bw-ja9l.12). Anything the SDK invents after this release gets a plain shield
 * — the honest answer is that we do not know how far it goes.
 */
const MODE_ICON: Record<string, typeof Shield> = {
  default: ShieldCheck,
  plan: ShieldCheck,
  acceptEdits: ShieldHalf,
  dontAsk: ShieldAlert,
  auto: ShieldAlert,
  bypassPermissions: ShieldOff,
};

/** The mode's name and colour, both off the one table (§8.2.4). */
export function modeWords(
  mode: string | null,
): { label: string; tone: typeof UNKNOWN_MODE_TONE; Mark: typeof Shield } | null {
  if (!mode) return null;
  const known = PERMISSION_MODE[mode];
  const Mark = MODE_ICON[mode] ?? Shield;
  return known
    ? { label: known.label, tone: known.tone, Mark }
    : { label: inWords(mode), tone: UNKNOWN_MODE_TONE, Mark };
}

/**
 * The mode's own shield, for anywhere outside this line that draws one.
 *
 * The picker under the message input wore a fixed `ShieldCheck` whatever the chat
 * was set to, so a chat that had stopped asking altogether still showed the
 * mark for one that asks (bw-ja9l.12).
 */
export function ModeMark({ mode, className }: { mode: string | null; className?: string }) {
  const Mark = modeWords(mode)?.Mark ?? Shield;
  return <Mark className={className} aria-hidden="true" />;
}

/**
 * The pair.
 *
 * Nothing at all when neither is known: a chat whose record says neither draws
 * an empty line rather than a badge guessing on its behalf, because the guess
 * available — the user's own settings — is about this machine and not about
 * the terminal that chat is running in (bw-ja9l.2).
 */
export function ModelModeChips({
  model,
  permissionMode,
  models,
  effort,
  efforts = [],
  collaborationMode,
  collaborationModes = [],
  providers = [],
  className,
}: {
  model: string | null;
  permissionMode: string | null;
  /** The picker's own list, empty for a chat nothing here is driving. */
  models: ModelChoice[];
  effort?: string | null;
  efforts?: EffortChoice[];
  collaborationMode?: string | null;
  collaborationModes?: CollaborationModeChoice[];
  /** What the agent says about the API it is pointed at, where it says anything. */
  providers?: ApiProvider[];
  className?: string;
}) {
  const mode = modeWords(permissionMode);
  const named = modelWords(model, models);
  // A chat this app drives with no model pinned is on the provider's default, and
  // saying so is the same fact the picker's top row carries. A chat it does not
  // drive has nothing to say until its record answers.
  const modelLabel = named ?? (models.length ? PROVIDER_DEFAULT_LABEL : null);
  const effortLabel = effort
    ? efforts.find((choice) => choice.value === effort)?.displayName ?? effortInWords(effort)
    : null;
  const endpoint = endpointWords(providers);
  const collaborationLabel = collaborationMode
    ? collaborationModes.find((choice) => choice.value === collaborationMode)?.displayName ?? inWords(collaborationMode)
    : null;

  return (
    <span
      data-testid="session-meta"
      data-model={model ?? ''}
      data-mode={permissionMode ?? ''}
      data-effort={effort ?? ''}
      data-collaboration-mode={collaborationMode ?? ''}
      // `min-w-0 shrink truncate` is the whole reason this group exists: left at
      // its full width the chips inside shrank under their own words and what
      // the chat was running printed straight across the folder chip beside it,
      // which is `shrink-0` and never gives way (bw-7ks.22.15).
      //
      // The spacing is the LINE's and not this group's, and it has to stay that
      // way. The group only makes these two chips shrink together; it is not
      // visible, and spacing them closer than the line spaces everything else
      // rendered the four chips as two pairs — 12px, 6px,
      // 12px across the row (bw-ja9l.10). {@link CHIP_GAP} is the one value,
      // read here and by the line itself.
      className={cn('flex min-w-0 shrink items-center truncate whitespace-nowrap', CHIP_GAP, className)}
    >
      {modelLabel && (
        <Tooltip label={model ? `Model — ${model}` : 'Model — the provider’s own default'}>
          <Badge
            // Hashed off the model's family and never off the words: the words
            // are the picker's where there is a picker and `inWords` where there
            // is not, so hashing them gave one model two colours across the
            // driven and the followed case (bw-ja9l.6).
            hue={hueFor(model ? modelKey(model) : modelLabel)}
            appearance="light"
            size="sm"
            shape="circle"
            data-testid="chat-model-chip"
            data-model={model ?? ''}
            className="min-w-0 shrink gap-1 truncate"
          >
            {/* The same mark the model picker under the message input wears, so the
                two are read as one setting seen twice (bw-ja9l.12). */}
            <Cpu className="size-3 shrink-0" aria-hidden="true" />
            <span className="min-w-0 truncate">{modelLabel}</span>
          </Badge>
        </Tooltip>
      )}
      {mode && (
        <Tooltip label={`Permission mode — ${mode.label}`}>
          <Badge
            variant={mode.tone}
            // Ringed, not merely tinted. Every other chip on this line carries a
            // colour the DATA hashed to, and a hashed chip is forced to `outline`
            // and drawn with a ring (badge.tsx). A tint alone left this one as a
            // run of coloured text between two pills — the odd thing out on the
            // one line whose whole job is that the mode is read.
            appearance="outline"
            size="sm"
            shape="circle"
            data-testid="chat-mode-chip"
            data-mode={permissionMode ?? ''}
            data-tone={mode.tone}
            className="min-w-0 shrink gap-1 truncate"
          >
            <mode.Mark className="size-3 shrink-0" aria-hidden="true" />
            <span className="min-w-0 truncate">{mode.label}</span>
          </Badge>
        </Tooltip>
      )}
      {effortLabel && (
        <Tooltip label={`Reasoning effort — ${effortLabel}`}>
          <Badge
            variant="secondary"
            appearance="outline"
            size="sm"
            shape="circle"
            data-testid="chat-effort-chip"
            data-effort={effort ?? ''}
            className="min-w-0 shrink gap-1 truncate"
          >
            <Gauge className="size-3 shrink-0" aria-hidden="true" />
            <span className="min-w-0 truncate">{effortLabel}</span>
          </Badge>
        </Tooltip>
      )}
      {collaborationLabel && (
        <Tooltip label={`Collaboration mode — ${collaborationLabel}`}>
          <Badge
            variant="secondary"
            appearance="outline"
            size="sm"
            shape="circle"
            data-testid="chat-collaboration-mode-chip"
            data-collaboration-mode={collaborationMode ?? ''}
            className="min-w-0 shrink gap-1 truncate"
          >
            <Workflow className="size-3 shrink-0" aria-hidden="true" />
            <span className="min-w-0 truncate">{collaborationLabel}</span>
          </Badge>
        </Tooltip>
      )}
      {endpoint && (
        <Tooltip label={endpoint.title}>
          <Badge
            variant="warning"
            appearance="outline"
            size="sm"
            shape="circle"
            data-testid="chat-endpoint-chip"
            className="min-w-0 shrink gap-1 truncate"
          >
            <Cloud className="size-3 shrink-0" aria-hidden="true" />
            <span className="min-w-0 truncate">{endpoint.label}</span>
          </Badge>
        </Tooltip>
      )}
    </span>
  );
}
