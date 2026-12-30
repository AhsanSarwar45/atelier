'use client';

/**
 * The settings of a chat that its first message will create
 * (chat-host.ts, `fresh`). Nothing of that chat exists on the server yet, so
 * what the user chooses is kept in this tab, as the text in its message input
 * is, and goes with the first message.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import { askProvider } from '@/workbench/ask-provider';
import type { SessionView } from '@/workbench/fold';
import { starredRow, type DefaultModel } from '@/workbench/model-rows';
import type { NewChatDefaults } from '@/workbench/new-chat-defaults';
import { SYSTEM_PROFILE, type EffortChoice, type ModelChoice, type Provider, type WbpCommand, type WorkersChoice } from '@/workbench/protocol';
import { firstAvailableProvider, providerInfo, providerIsAvailable, type ProviderInfo } from '@/workbench/providers';
import { useModelsRevision } from '@/workbench/use-models-revision';

/** What the user chose, in the words of `session.start`. Nothing in it means the defaults. */
export interface FreshChatSettings {
  provider?: Provider;
  profileId?: string;
  model?: string;
  effort?: string;
  permissionMode?: string;
  autoApprove?: boolean;
  workers?: WorkersChoice;
}

const KEY = 'workbench.fresh-chat-settings.';

function kept(id: string | null): FreshChatSettings {
  try {
    return JSON.parse((id && sessionStorage.getItem(KEY + id)) || '{}') as FreshChatSettings;
  } catch {
    return {};
  }
}

function keep(id: string, settings: FreshChatSettings): void {
  try {
    sessionStorage.setItem(KEY + id, JSON.stringify(settings));
  } catch {
    // Without storage they last as long as the chat is on the screen.
  }
}

/** The chat exists, and has its settings itself. */
export function forgetFreshChatSettings(id: string): void {
  try {
    sessionStorage.removeItem(KEY + id);
  } catch {
    // Nothing was kept.
  }
}

/** `settings` after a command that would change them in a chat that exists. */
export function changed(settings: FreshChatSettings, command: WbpCommand): FreshChatSettings {
  switch (command.type) {
    case 'session.profile': {
      const moves = command.provider !== undefined && command.provider !== settings.provider;
      // A model, an effort and a permission mode are the provider's own words.
      const { model: _model, effort: _effort, permissionMode: _mode, ...rest } = settings;
      return { ...(moves ? rest : settings), provider: command.provider ?? settings.provider, profileId: command.profileId };
    }
    case 'session.model':
      return { ...settings, model: command.model };
    case 'session.effort':
      return { ...settings, effort: command.effort };
    case 'session.mode':
      return { ...settings, permissionMode: command.mode };
    case 'session.auto-approve':
      return { ...settings, autoApprove: command.on };
    case 'session.workers':
      return { ...settings, workers: command.workers ?? undefined };
    default:
      throw new Error(`A chat that does not exist yet has no ${command.type}.`);
  }
}

/** `reason` is why there is no list yet, when the server knows: asking again is no use. */
interface Offer {
  models: ModelChoice[];
  efforts: EffortChoice[];
  reason: string | null;
}

const NO_OFFER: Offer = { models: [], efforts: [], reason: null };

/**
 * The settings of chat `id` while it does not exist: what a new chat would
 * start with, and over it what the user chose. `reading` asks the account for
 * its models and efforts, which can start the provider's program, so it is
 * true only while the settings are open.
 */
export function useFreshChatSettings(
  id: string | null,
  { defaults, providers, accountOf, starredModel, starredEffort, startMode, reading }: {
    defaults: NewChatDefaults;
    providers: ProviderInfo[];
    /** The account a new chat on a provider starts on. */
    accountOf: (provider: Provider) => string;
    /** The default model and effort of each provider's account, once they are read. */
    starredModel: Partial<Record<Provider, DefaultModel>>;
    starredEffort: Partial<Record<Provider, string>>;
    startMode?: (provider: ProviderInfo) => string | undefined;
    reading: boolean;
  },
) {
  const [chosen, setChosen] = useState<{ id: string | null; settings: FreshChatSettings }>(() => ({ id, settings: kept(id) }));
  const settings = useMemo(() => (chosen.id === id ? chosen.settings : kept(id)), [chosen, id]);

  const provider = settings.provider ?? (providerIsAvailable(providers, defaults.provider) ? defaults.provider : firstAvailableProvider(providers)) ?? '';
  const profileId = settings.profileId ?? accountOf(provider);
  const info = providerInfo(providers, provider);

  const change = useCallback(
    async (command: WbpCommand) => {
      if (!id) return;
      // Every choice is about the agent that is shown, so it is chosen with it.
      const next = changed({ ...settings, provider, profileId }, command);
      keep(id, next);
      setChosen({ id, settings: next });
    },
    [id, settings, provider, profileId],
  );

  const asked = id && reading && provider ? JSON.stringify([provider, profileId, settings.model ?? null]) : null;
  const [offer, setOffer] = useState<(Offer & { asked: string; account: string; error: string | null }) | null>(null);
  const [attempt, setAttempt] = useState(0);
  const revision = useModelsRevision(provider);
  useEffect(() => {
    if (!asked) return;
    let gone = false;
    const [of, account, model] = JSON.parse(asked) as [Provider, string, string | null];
    askProvider<Partial<Offer>>({ type: 'provider.models', provider: of, profileId: account, ...(model ? { model } : {}) })
      .then(({ models = [], efforts = [], reason = null }) => ({ models, efforts, reason, error: models.length || reason ? null : 'The provider returned no models.' }))
      .catch((error: unknown) => ({ ...NO_OFFER, error: error instanceof Error ? error.message : String(error) }))
      .then((answer) => {
        if (gone) return;
        setOffer({ asked, account: `${of}:${account}`, ...answer });
        // Another model may not have the chosen effort.
        setChosen((was) => {
          const { effort, ...rest } = was.settings;
          if (was.id !== id || !effort || !answer.efforts.length || answer.efforts.some((one) => one.value === effort)) return was;
          keep(was.id!, rest);
          return { ...was, settings: rest };
        });
      });
    return () => {
      gone = true;
    };
  }, [id, asked, revision, attempt]);
  const retry = useCallback(() => {
    setOffer(null);
    setAttempt((n) => n + 1);
  }, []);
  // The list of the same account stays while another model's efforts are read.
  const offered = offer?.account === `${provider}:${profileId}` ? offer : null;

  const models = offered?.models ?? NO_OFFER.models;
  const efforts = offered?.efforts ?? NO_OFFER.efforts;
  const view = useMemo<Partial<SessionView>>(
    () => ({
      // It waits for its first message, not for an agent.
      state: 'idle',
      stateLabel: '',
      provider: provider || null,
      profile: profileId === SYSTEM_PROFILE ? null : profileId,
      model: settings.model ?? starredRow(models, starredModel[provider]),
      effort: settings.effort ?? starredEffort[provider] ?? null,
      permissionMode: settings.permissionMode ?? (info ? startMode?.(info) ?? info.startMode : null),
      autoApprove: settings.autoApprove ?? defaults.autoApprove ?? false,
      workers: settings.workers ?? null,
    }),
    [provider, profileId, settings, info, startMode, defaults.autoApprove, models, starredModel, starredEffort],
  );

  return {
    settings,
    change,
    view,
    provider,
    models,
    efforts,
    modes: info?.modes,
    /** Whether the account's models are being read. */
    pending: asked !== null && !offered,
    error: offered?.error ?? null,
    reason: offered?.reason ?? null,
    retry,
  };
}
