/**
 * How the AI search runs: the agent, its account, model and effort, and how
 * long a search may take. Each change is saved as it is made, and the screen
 * redraws from what the server answers (server/src/routes/search_settings.rs).
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { useProviderModels } from '@/components/settings/use-provider-models';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { saveSearchSettings, searchSettings, type SearchSettings as Settings } from '@/lib/api';
import { SYSTEM_PROFILE } from '@/workbench/protocol';

/** The value a Select holds for "nothing chosen", which Radix will not take as "". */
const DEFAULT = '__default__';

const PROVIDERS = [
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'Codex' },
  { value: 'local', label: 'Local' },
];

const LIMITS = [
  { value: 30, label: '30 seconds' },
  { value: 60, label: '1 minute' },
  { value: 120, label: '2 minutes' },
  { value: 300, label: '5 minutes' },
  { value: 600, label: '10 minutes' },
];

/** The chooser brings its own Default, so the catalogue's is left out. */
const named = (choices: { value: string; label: string }[]) => choices.filter((c) => c.value !== 'default');

export function Choose({
  id,
  value,
  choices,
  onChange,
}: {
  id: string;
  value: string | null;
  choices: { value: string; label: string }[];
  onChange: (value: string | null) => void;
}) {
  const listed = value && !choices.some((c) => c.value === value) ? [...choices, { value, label: value }] : choices;
  return (
    <Select value={value ?? DEFAULT} onValueChange={(v) => onChange(v === DEFAULT ? null : v)}>
      <SelectTrigger id={id} className="w-full sm:w-56" data-testid={id}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={DEFAULT}>Default</SelectItem>
        {listed.map((choice) => (
          <SelectItem key={choice.value} value={choice.value}>
            {choice.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

export function SearchSettings() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [typedModel, setTypedModel] = useState('');

  useEffect(() => {
    let gone = false;
    setUnread(null);
    searchSettings()
      .then((it) => {
        if (gone) return;
        setSettings(it);
        setTypedModel(it.model ?? '');
      })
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
        const it = await saveSearchSettings({ ...settings, ...patch });
        setSettings(it);
        setTypedModel(it.model ?? '');
      } catch (e) {
        setRefused(e instanceof Error ? e.message : String(e));
      }
    },
    [settings],
  );

  const provider = settings?.provider === 'codex' ? 'codex' : 'claude';
  const { profiles } = useProfiles(provider);
  const offered = useProviderModels(settings?.provider === 'claude' || settings?.provider === 'codex' ? provider : null, settings?.profile);

  if (unread) {
    return (
      <ReadFailed
        data-testid="search-settings-error"
        what="Couldn’t load search settings."
        why={unread}
        onRetry={() => setAttempt((n) => n + 1)}
      />
    );
  }
  if (!settings) return null;

  const hosted = settings.provider === 'claude' || settings.provider === 'codex';
  return (
    <SettingsGroup data-testid="search-settings">
      <SettingRow label="Provider" description="Agent used to answer AI search questions" htmlFor="search-provider">
        <Choose
          id="search-provider"
          value={settings.provider}
          choices={PROVIDERS}
          // A different agent has different accounts, models and efforts.
          onChange={(provider) =>
            void save({
              provider: provider as Settings['provider'],
              profile: null,
              model: null,
              effort: null,
            })
          }
        />
      </SettingRow>
      {hosted && profiles && (
        <SettingRow label="Account" description="Provider account used for AI search">
          <AccountPicker
            provider={provider}
            profiles={profiles}
            value={settings.profile}
            onChange={(id) => void save({ profile: id === SYSTEM_PROFILE ? null : id })}
          />
        </SettingRow>
      )}
      {settings.provider && (
        <SettingRow label="Model" description="Model used for AI search answers" htmlFor="search-model">
          {hosted ? (
            <Choose
              id="search-model"
              value={settings.model}
              choices={named(offered.models)}
              onChange={(model) => void save({ model })}
            />
          ) : (
            <Input
              id="search-model"
              data-testid="search-model"
              value={typedModel}
              placeholder="Default"
              className="w-full sm:w-56"
              onChange={(e) => setTypedModel(e.target.value)}
              onBlur={() => typedModel.trim() !== (settings.model ?? '') && void save({ model: typedModel.trim() || null })}
              onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
            />
          )}
        </SettingRow>
      )}
      {hosted && (
        <SettingRow label="Effort" description="Reasoning used for each AI search" htmlFor="search-effort">
          <Choose
            id="search-effort"
            value={settings.effort}
            choices={offered.efforts}
            onChange={(effort) => void save({ effort })}
          />
        </SettingRow>
      )}
      <SettingRow label="Time limit" description="Maximum time allowed for one AI search" htmlFor="search-time-limit">
        <Select
          value={String(settings.timeLimitSeconds)}
          onValueChange={(seconds) => void save({ timeLimitSeconds: Number(seconds) })}
        >
          <SelectTrigger id="search-time-limit" className="w-full sm:w-56" data-testid="search-time-limit">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {(LIMITS.some((l) => l.value === settings.timeLimitSeconds)
              ? LIMITS
              : [
                  ...LIMITS,
                  {
                    value: settings.timeLimitSeconds,
                    label: `${settings.timeLimitSeconds} seconds`,
                  },
                ]
            ).map((limit) => (
              <SelectItem key={limit.value} value={String(limit.value)}>
                {limit.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {refused && (
        <p data-testid="search-settings-refused" className="px-3 py-2 text-sm text-red-500">
          {refused}
        </p>
      )}
    </SettingsGroup>
  );
}
