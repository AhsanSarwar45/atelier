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

import { AgentPicker, automatic, useAgentProviders } from '@/components/settings/agent-picker';
import { SettingsGroup } from '@/components/settings/section';
import { ReadFailed } from '@/components/ui/read-failed';
import {
  commitMessageSettings,
  saveCommitMessageSettings,
  type CommitMessageSettings as Settings,
} from '@/lib/api';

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

  const { options, first } = useAgentProviders((p) => p.can.shortRuns === true, settings?.provider);

  if (unread) {
    return (
      <ReadFailed
        data-testid="commit-message-settings-error"
        what="Couldn’t load commit message settings."
        why={unread}
        onRetry={() => setAttempt((n) => n + 1)}
      />
    );
  }
  if (!settings) return null;

  return (
    <SettingsGroup title="Commit messages" description="The agent that writes a commit message in the Git panel." data-testid="commit-message-settings">
      <AgentPicker
        testId="commit-message"
        name="Commit message"
        value={settings}
        providers={options}
        unset={automatic(first)}
        onChange={({ provider, profile, model, effort }) => void save({ provider, profile, model, effort })}
      />
      {refused && (
        <p data-testid="commit-message-settings-refused" role="alert" className="px-3 py-2 text-sm text-danger">
          {refused}
        </p>
      )}
    </SettingsGroup>
  );
}
