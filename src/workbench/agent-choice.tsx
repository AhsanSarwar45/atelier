'use client';

/**
 * Choosing what an agent beside a chat runs on: a provider account, then a
 * model and an effort from what that account offers. The Workers picker on
 * the chat bar and a watcher's card share these, so both read the same.
 */

import { useEffect, useState, type ReactNode } from 'react';

import { Check } from 'lucide-react';

import {
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';
import { accountLabel } from '@/workbench/account-name';
import { modelName } from '@/workbench/model-names';
import { SYSTEM_PROFILE, type Provider, type EffortChoice, type ModelChoice, type ProfileChoice } from '@/workbench/protocol';
import { providersThatCan, useProviders, type ModelMaker, type ProviderInfo } from '@/workbench/providers';
import { useModelsRevision } from '@/workbench/use-models-revision';
import { sendCommand } from '@/workbench/use-session';

/** One account an agent can run on, as `provider:profile`. */
export type AccountOption = { value: string; label: string; provider: Provider; profileId: string };

/** Every account of every provider that can start, named as the Workers picker names them. */
export function accountOptions(accounts: Partial<Record<Provider, ProfileChoice[]>>, providers: ProviderInfo[]): AccountOption[] {
  const options: AccountOption[] = [];
  for (const { provider, name, available } of providersThatCan(providers, 'accounts')) {
    if (!available) continue;
    const listed = accounts[provider]?.length ? accounts[provider]! : [{ id: SYSTEM_PROFILE, provider, name, system: true }];
    for (const profile of listed) {
      options.push({
        value: `${provider}:${profile.id}`,
        label: listed.length > 1 ? `${name} · ${accountLabel(profile)}` : name,
        provider,
        profileId: profile.id,
      });
    }
  }
  return options;
}

/** The accounts of every provider that has them, read once per mount. */
export function useAccounts(): Partial<Record<Provider, ProfileChoice[]>> {
  const [accounts, setAccounts] = useState<Partial<Record<Provider, ProfileChoice[]>>>({});
  const accounted = providersThatCan(useProviders(), 'accounts')
    .map((entry) => entry.provider)
    .join(' ');
  useEffect(() => {
    let gone = false;
    void Promise.all(
      accounted.split(' ').filter(Boolean).map(async (provider) => {
        const answer = await sendCommand<{ profiles?: ProfileChoice[] }>({ type: 'profiles.list', provider });
        return [provider, answer?.profiles ?? []] as const;
      }),
    )
      .then((pairs) => {
        if (!gone) setAccounts(Object.fromEntries(pairs));
      })
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [accounted]);
  return accounts;
}

/** The models and efforts account `profileId` of `provider` offers, asked for chat `sessionId`, or for one that does not exist yet. */
export function useOffered(sessionId: string | null, provider: Provider | undefined, profileId: string | null | undefined) {
  const [offered, setOffered] = useState<{ models: ModelChoice[]; efforts: EffortChoice[] }>({ models: [], efforts: [] });
  const revision = useModelsRevision(provider);
  useEffect(() => {
    let current = true;
    if (!provider) {
      setOffered({ models: [], efforts: [] });
      return () => {
        current = false;
      };
    }
    sendCommand<{ models?: ModelChoice[]; efforts?: EffortChoice[] }>(
      sessionId ? { type: 'workers.models', sessionId, provider, profileId } : { type: 'provider.models', provider, profileId },
    )
      .then((answer) => {
        if (current) setOffered({ models: answer?.models ?? [], efforts: answer?.efforts ?? [] });
      })
      .catch(() => {
        if (current) setOffered({ models: [], efforts: [] });
      });
    return () => {
      current = false;
    };
  }, [sessionId, provider, profileId, revision]);
  return offered;
}

/** The model and effort rows of a menu, with Default first and a choice no longer offered still named. */
export function modelAndEffortOptions(
  makers: ModelMaker[],
  offered: { models: ModelChoice[]; efforts: EffortChoice[] },
  model?: string | null,
  effort?: string | null,
) {
  const models = [
    { value: 'default', label: 'Default' },
    ...offered.models.map((m) => ({ value: m.value, label: modelName(makers, m.value, m.displayName) ?? m.displayName, hint: m.description })),
  ];
  if (model && !models.some((m) => m.value === model)) models.push({ value: model, label: modelName(makers, model) ?? model, hint: undefined });
  const efforts = [
    { value: 'default', label: 'Default' },
    ...offered.efforts.map((e) => ({ value: e.value, label: e.displayName, hint: e.description })),
  ];
  if (effort && !efforts.some((e) => e.value === effort)) efforts.push({ value: effort, label: effort, hint: undefined });
  return { models, efforts };
}

/**
 * A description with its separators tied to the phrase they close.
 *
 * These lines wrap — a model's description runs to three lines in a 288px
 * menu — and a `·` with an ordinary space on both sides is free to fall to the
 * head of the next line, which is how every alias row came to open its second
 * line on a stray dot (bw-xtic.10). Binding the space *before* each `·` keeps
 * it with the clause it ends, and leaves the space after it to break on.
 *
 * Takes the description as the option holds it, which is to say possibly not at
 * all: an option with nothing to say passes straight through.
 */
export function glued(text: string | undefined): string | undefined {
  return text?.replace(/ · /g, '\u00a0· ');
}

/**
 * The check beside the picked row of a setting menu. Bold text alone was hard
 * to tell from the rows around it. Every row keeps the space, so the labels
 * line up whichever one is picked.
 */
export function PickedMark({ picked, testid }: { picked: boolean; testid: string }) {
  return (
    <span className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center" aria-hidden>
      {picked && <Check data-testid={`${testid}-picked-mark`} className="h-3.5 w-3.5 text-primary" />}
    </span>
  );
}

/**
 * One setting inside an agent's menu (a chat's workers, a watcher): its name and value, opening the
 * list to choose from. `inline` lists the choices in the menu itself, for a
 * phone, where a submenu beside the menu would run off the screen.
 */
export function ChoiceSubmenu({
  icon,
  label,
  name,
  testid,
  current,
  inline = false,
  unavailable,
  options,
  onPick,
}: {
  icon: ReactNode;
  /** The setting's full name, for screen readers. */
  label: string;
  /** What the row says, inside the menu. */
  name: string;
  testid: string;
  current: string;
  inline?: boolean;
  /** Why it cannot be set now. The row still shows, so the setting can be found. */
  unavailable?: string;
  options: { value: string; label: string; hint?: string }[];
  onPick: (value: string) => void;
}) {
  const shown = unavailable ?? options.find((o) => o.value === current)?.label ?? current;
  const choices = options.map((o) => (
    <DropdownMenuItem
      key={o.value}
      data-testid={`${testid}-option`}
      data-value={o.value}
      data-picked={o.value === current}
      role="menuitemradio"
      aria-checked={o.value === current}
      onSelect={() => onPick(o.value)}
      className="group items-start gap-2"
    >
      <PickedMark picked={o.value === current} testid={testid} />
      <span className="flex min-w-0 flex-1 flex-col items-start gap-0.5">
        <span className={cn('flex max-w-full items-center gap-2 truncate text-sm', o.value === current && 'font-semibold text-foreground')}>{o.label}</span>
        {o.hint && <span className="text-pretty text-left text-xs text-muted-foreground group-focus:text-accent-foreground">{glued(o.hint)}</span>}
      </span>
    </DropdownMenuItem>
  ));
  if (inline) {
    return (
      <div className="px-1 py-0.5" role="group" aria-label={label}>
        <DropdownMenuLabel
          data-testid={testid}
          data-current={current}
          data-disabled={unavailable ? '' : undefined}
          className={cn('flex items-center gap-2 text-muted-foreground [&>svg]:size-4', unavailable && 'opacity-50')}
        >
          {icon}
          {name}
          {unavailable && <span className="ml-auto min-w-0 truncate pl-2 text-xs font-normal">{unavailable}</span>}
        </DropdownMenuLabel>
        {!unavailable && choices}
      </div>
    );
  }
  return (
    <div className="px-1 py-0.5">
      <DropdownMenuSub>
        <DropdownMenuSubTrigger data-testid={testid} data-current={current} disabled={Boolean(unavailable)} aria-label={`${label}: ${shown}`} className="text-muted-foreground">
          {icon}
          <span className="text-foreground">{name}</span>
          <span className="ml-auto min-w-0 truncate pl-2 text-xs">{shown}</span>
        </DropdownMenuSubTrigger>
        <DropdownMenuSubContent className="max-h-80 w-64 overflow-y-auto" data-testid={`${testid}-menu`}>
          {choices}
        </DropdownMenuSubContent>
      </DropdownMenuSub>
    </div>
  );
}
