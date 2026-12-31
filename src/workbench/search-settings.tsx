/**
 * How the AI search runs: the agent, its account, model and effort, and how
 * long a search may take. Each change is saved as it is made, and the screen
 * redraws from what the server answers (server/src/routes/search_settings.rs).
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { AgentPicker, automatic, useAgentProviders } from '@/components/settings/agent-picker';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { useFieldIds } from '@/hooks/use-field-ids';
import { saveSearchSettings, searchSettings, type SearchSettings as Settings } from '@/lib/api';

const LIMITS = [
  { value: 30, label: '30 seconds' },
  { value: 60, label: '1 minute' },
  { value: 120, label: '2 minutes' },
  { value: 300, label: '5 minutes' },
  { value: 600, label: '10 minutes' },
];

export function SearchSettings() {
  const fieldId = useFieldIds();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let gone = false;
    setUnread(null);
    searchSettings()
      .then((it) => {
        if (!gone) setSettings(it);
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
        setSettings(await saveSearchSettings({ ...settings, ...patch }));
      } catch (e) {
        setRefused(e instanceof Error ? e.message : String(e));
      }
    },
    [settings],
  );

  const { options, first } = useAgentProviders((p) => p.can.shortRuns === true, settings?.provider);

  if (unread) {
    return (
      <ReadFailed
        data-testid="search-settings-error"
        what="Couldn’t load chat search settings."
        why={unread}
        onRetry={() => setAttempt((n) => n + 1)}
      />
    );
  }
  if (!settings) return null;

  return (
    <SettingsGroup title="Chat search" description="The agent that answers a search question." data-testid="search-settings">
      <AgentPicker
        testId="search"
        name="Chat search"
        value={settings}
        providers={options}
        unset={automatic(first)}
        onChange={({ provider, profile, model, effort }) => void save({ provider, profile, model, effort })}
      />
      <SettingRow label="Time limit" description="Maximum time allowed for one AI search" htmlFor={fieldId('time-limit')}>
        <Select
          value={String(settings.timeLimitSeconds)}
          onValueChange={(seconds) => void save({ timeLimitSeconds: Number(seconds) })}
        >
          <SelectTrigger id={fieldId('time-limit')} className="w-full sm:w-64" data-testid="search-time-limit">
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
        <p data-testid="search-settings-refused" role="alert" className="px-3 py-2 text-sm text-danger">
          {refused}
        </p>
      )}
    </SettingsGroup>
  );
}
