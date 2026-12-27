/**
 * What a chat is running, on the line above it: the model, and how much it asks.
 *
 * Both were drawn as one run of grey text in the tool's own spelling, an inch
 * from a picker that calls the same setting by its name. The words are settled
 * once, in {@link modelWords} and {@link modeWords}, and both the picker and
 * this read them from there (bw-ja9l.1).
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

import { Cloud, Cpu, Gauge, Shield, Workflow } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Tooltip } from '@/components/ui/tooltip';
import { hueFor } from '@/lib/hue';
import { cn } from '@/lib/utils';
import { effortInWords, inWords } from '@/workbench/in-words';
import { modelKey, modelWords, PROVIDER_DEFAULT_LABEL } from '@/workbench/model-names';
import type { ApiProvider, CollaborationModeChoice, EffortChoice, ModelChoice, Provider } from '@/workbench/protocol';
import { modeWords } from '@/workbench/provider-modes';
import { useProvider, useProviderList } from '@/workbench/providers';

/**
 * The endpoint a chat is talking to, drawn only when it is not the ordinary one.
 *
 * The agent reports this itself, and for nearly every chat the answer is the
 * API its maker runs: a chip saying so on every chat forever would be noise.
 * Which address is ordinary is the provider's fact, so the server marks it
 * (`ordinary`). The chip exists for the other answer: a chat on another cloud,
 * or pointed at a proxy, is spending different money and answering to a
 * different account, and until this was read the screen said nothing about it
 * at all (bw-t26l.20).
 */
export function endpointWords(providers: ApiProvider[]): { label: string; title: string } | null {
  const current = providers.find((provider) => provider.current)?.current;
  if (!current || current.ordinary !== false) return null;
  // Its host, not the whole URL: a chip is a few characters wide and the rest
  // of the address is in the tooltip beside it.
  let host = current.baseUrl;
  try {
    host = new URL(current.baseUrl).host || current.baseUrl;
  } catch {
    // Not a URL the browser will parse. Then the string it sent is the answer.
  }
  return {
    label: current.ownApi ? host : inWords(current.apiType),
    title: `API — ${inWords(current.apiType)} at ${current.baseUrl}`,
  };
}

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
 * The mode's own shield, for anywhere outside this line that draws one.
 *
 * The picker under the message input wore a fixed `ShieldCheck` whatever the chat
 * was set to, so a chat that had stopped asking altogether still showed the
 * mark for one that asks (bw-ja9l.12).
 */
export function ModeMark({ provider, mode, className }: { provider: Provider | null | undefined; mode: string | null; className?: string }) {
  const Mark = modeWords(useProvider(provider), mode)?.Mark ?? Shield;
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
  provider,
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
  /** Whose words the mode is read in. */
  provider: Provider | null | undefined;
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
  const { makers } = useProviderList();
  const mode = modeWords(useProvider(provider), permissionMode);
  const named = modelWords(makers, model, models);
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
            hue={hueFor(model ? modelKey(makers, model) : modelLabel)}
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
