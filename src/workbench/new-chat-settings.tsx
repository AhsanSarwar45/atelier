/**
 * What a new chat starts with: its agent, whether auto-approve is enabled and
 * the agent its workers run on. The same values the New chat dialog's own
 * pickers keep, so the model and effort are the account's defaults.
 */
'use client';

import { useEffect, useState } from 'react';

import { AgentPicker, automatic, useAgentProviders, type AgentValue } from '@/components/settings/agent-picker';
import { readDefaults, writeDefault, type Scope } from '@/components/settings/provider-settings-api';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { ReadFailed } from '@/components/ui/read-failed';
import { Switch } from '@/components/ui/switch';
import { savedModel, type ProviderDefaultsReply } from '@/workbench/model-rows';
import {
  readNewChatDefaults,
  saveNewChatAutoApprove,
  saveNewChatProfile,
  saveNewChatProvider,
  saveNewChatWorkers,
  type NewChatDefaults,
} from '@/workbench/new-chat-defaults';
import { providerCan, useProviders } from '@/workbench/providers';

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function NewChatSettings() {
  const [defaults, setDefaults] = useState<NewChatDefaults | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [account, setAccount] = useState<ProviderDefaultsReply | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let live = true;
    setUnread(null);
    readNewChatDefaults()
      .then((read) => live && setDefaults(read))
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
  }, [attempt]);

  const provider = defaults?.provider ?? null;
  const profile = (provider && defaults?.profiles[provider]) || null;
  useEffect(() => {
    setAccount(null);
    if (!provider) return;
    let live = true;
    readDefaults(provider, { kind: 'account', profileId: profile ?? undefined })
      .then((read) => live && setAccount(read))
      .catch((e: unknown) => live && setProblem(said(e)));
    return () => {
      live = false;
    };
  }, [provider, profile]);

  const all = useProviders();
  const chats = useAgentProviders(() => true, provider);
  const workers = useAgentProviders((p) => providerCan([p], p.provider, 'accounts'), defaults?.workers?.provider);

  if (unread) {
    return <ReadFailed what="Couldn’t load new chat settings." why={unread} onRetry={() => setAttempt((n) => n + 1)} />;
  }
  if (!defaults) return null;

  const run = async (work: () => Promise<void>) => {
    setProblem(null);
    try {
      await work();
    } catch (e) {
      setProblem(said(e));
    }
  };
  const agent: AgentValue = { provider, profile, model: account ? savedModel(account) : null, effort: account?.effort ?? null };
  const change = (next: AgentValue) =>
    run(async () => {
      if (next.provider !== provider) return setDefaults(await saveNewChatProvider(next.provider));
      if (!provider) return;
      if (next.profile !== profile) return setDefaults(await saveNewChatProfile(provider, next.profile));
      const scope: Scope = { kind: 'account', profileId: profile ?? undefined };
      if (next.model !== agent.model) setAccount(await writeDefault(provider, scope, 'model', next.model));
      else if (next.effort !== agent.effort) setAccount(await writeDefault(provider, scope, 'effort', next.effort));
    });
  const w = defaults.workers;

  return (
    <div data-settings-part>
      <SettingsGroup title="New chats" data-testid="new-chat-settings">
        <AgentPicker
          testId="new-chat"
          name="New chat"
          value={agent}
          providers={chats.options}
          unset={automatic(chats.first)}
          defaults={account}
          withoutModel={!providerCan(all, provider, 'defaults')}
          onChange={(next) => void change(next)}
        />
        <SettingRow label="Auto-approve" description="New chats approve each tool request for you">
          <Switch
            aria-label="Auto-approve new chats"
            checked={defaults.autoApprove === true}
            onCheckedChange={(on) => void run(async () => setDefaults(await saveNewChatAutoApprove(on)))}
            data-testid="new-chat-auto-approve"
          />
        </SettingRow>
      </SettingsGroup>
      <SettingsGroup title="Workers" description="The agent a new chat gives work to." data-testid="new-chat-workers-settings">
        <AgentPicker
          testId="new-chat-workers"
          name="Workers"
          value={{ provider: w?.provider ?? null, profile: w?.profileId ?? null, model: w?.model ?? null, effort: w?.effort ?? null }}
          providers={workers.options}
          unset="None"
          onChange={(next) =>
            void run(async () =>
              setDefaults(
                await saveNewChatWorkers(
                  next.provider && {
                    provider: next.provider,
                    ...(next.profile && { profileId: next.profile }),
                    ...(next.model && { model: next.model }),
                    ...(next.effort && { effort: next.effort }),
                  } || null,
                ),
              ),
            )
          }
        />
      </SettingsGroup>
      {problem && (
        <p role="alert" className="mb-8 px-3 text-sm text-danger">
          {problem}
        </p>
      )}
    </div>
  );
}
