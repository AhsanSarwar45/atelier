/**
 * Which agent writes a commit message when the Git panel is asked for one
 * (bw-7s0up.12).
 *
 * The same shape as the AI search settings beside it: a provider, the account
 * it runs under, a model and an effort, each with a default that means "leave
 * it to the agent".
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { useProviderModels } from '@/components/settings/use-provider-models';
import { ReadFailed } from '@/components/ui/read-failed';
import {
  commitMessageSettings,
  saveCommitMessageSettings,
  type CommitMessageSettings as Settings,
} from '@/lib/api';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import { providerCan, useProviders } from '@/workbench/providers';
import { Choose, useShortRunChoices } from '@/workbench/search-settings';

/** The chooser brings its own Default, so the catalogue's is left out. */
const named = (choices: { value: string; label: string }[]) => choices.filter((c) => c.value !== 'default');

export function CommitMessageSettings() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let gone = false;
    setUnread(null);
    commitMessageSettings()
      .then((it) => !gone && setSettings(it))
      .catch((e) => !gone && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      gone = true;
    };
  }, [attempt]);

  const save = useCallback(
    async (patch: Partial<Settings>) => {
      if (!settings) return;
      setRefused(null);
      try {
        setSettings(await saveCommitMessageSettings({ ...settings, ...patch }));
      } catch (e) {
        setRefused(e instanceof Error ? e.message : String(e));
      }
    },
    [settings],
  );

  const providers = useProviders();
  const choices = useShortRunChoices(settings?.provider);
  const provider = providerCan(providers, settings?.provider, 'shortRuns') ? settings?.provider : null;
  const { profiles } = useProfiles(providerCan(providers, provider, 'accounts') ? provider : null);
  const offered = useProviderModels(provider, settings?.profile, undefined, settings?.model);

  if (unread) {
    return (
      <ReadFailed
        data-testid="commit-message-settings-error"
        what="Couldn’t load Git settings."
        why={unread}
        onRetry={() => setAttempt((n) => n + 1)}
      />
    );
  }
  if (!settings) return null;

  return (
    <SettingsGroup title="Commit messages" data-testid="commit-message-settings">
      <SettingRow
        label="Provider"
        description="Agent used to generate commit messages"
        htmlFor="commit-message-provider"
      >
        <Choose
          id="commit-message-provider"
          value={settings.provider}
          choices={choices}
          onChange={(provider) =>
            void save({
              provider,
              profile: null,
              model: null,
              effort: null,
            })
          }
        />
      </SettingRow>
      {provider && profiles && (
        <SettingRow label="Account" description="Provider account used to generate commit messages">
          <AccountPicker
            provider={provider}
            profiles={profiles}
            value={settings.profile}
            onChange={(id) => void save({ profile: id === SYSTEM_PROFILE ? null : id })}
          />
        </SettingRow>
      )}
      {provider && (
        <SettingRow
          label="Model"
          description="Model used to generate commit messages"
          htmlFor="commit-message-model"
        >
          <Choose
            id="commit-message-model"
            value={settings.model}
            choices={named(offered.models)}
            onChange={(model) => void save({ model })}
          />
        </SettingRow>
      )}
      {provider && (
        <SettingRow
          label="Effort"
          description="Reasoning used for each commit message"
          htmlFor="commit-message-effort"
        >
          <Choose
            id="commit-message-effort"
            value={settings.effort}
            choices={offered.efforts}
            onChange={(effort) => void save({ effort })}
          />
        </SettingRow>
      )}
      {refused && (
        <p data-testid="commit-message-settings-refused" className="px-3 py-2 text-sm text-red-500">
          {refused}
        </p>
      )}
    </SettingsGroup>
  );
}
