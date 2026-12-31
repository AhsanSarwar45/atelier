/**
 * What happens when an account runs into its usage limit.
 *
 * Two settings, both stored by the server, which is what watches the limits:
 * whether a chat stopped by a limit resumes on its own once it resets
 * (server/src/workbench/limit_resume.rs), and the usage level at which each
 * account stops every chat on it (usage-stop-settings.tsx).
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { ReadFailed } from '@/components/ui/read-failed';
import { Switch } from '@/components/ui/switch';
import { useFieldIds } from '@/hooks/use-field-ids';
import { limitSettings, saveLimitSettings, type LimitSettings as Settings } from '@/lib/api';
import { UsageStopSettings } from '@/workbench/usage-stop-settings';

/** How often which accounts are stopped is read again while the screen is open. */
const STOPPED_EVERY_MS = 30_000;

/** A server from before stop levels answers without them. */
function complete(settings: Settings): Settings {
  return { ...settings, stopAt: settings.stopAt ?? {}, stopped: settings.stopped ?? [] };
}

export function LimitSettings() {
  const fieldId = useFieldIds();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let gone = false;
    setUnread(null);
    limitSettings()
      .then((it) => !gone && setSettings(complete(it)))
      .catch((e) => !gone && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      gone = true;
    };
  }, [attempt]);

  // An account can stop or lift while the screen is open; only that is taken
  // from the fresh read, so a save in flight is not undone.
  useEffect(() => {
    const timer = window.setInterval(() => {
      limitSettings()
        .then((it) => setSettings((now) => (now ? { ...now, stopped: complete(it).stopped } : now)))
        .catch(() => {});
    }, STOPPED_EVERY_MS);
    return () => window.clearInterval(timer);
  }, []);

  const save = useCallback(async (next: Settings) => {
    setRefused(null);
    setSaving(true);
    try {
      setSettings(complete(await saveLimitSettings({ autoResume: next.autoResume, stopAt: next.stopAt })));
    } catch (e) {
      setRefused(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }, []);

  if (unread) {
    return (
      <ReadFailed
        data-testid="limit-settings-error"
        what="Couldn’t load the usage limit settings."
        why={unread}
        onRetry={() => setAttempt((n) => n + 1)}
      />
    );
  }
  if (!settings) return null;

  return (
    <>
      <SettingsGroup data-testid="limit-settings">
        <SettingRow
          label="Resume automatically"
          description="Chats stopped by a usage limit or a stop level continue once usage allows."
          htmlFor={fieldId('auto-resume')}
        >
          <Switch
            id={fieldId('auto-resume')}
            data-testid="limit-auto-resume"
            checked={settings.autoResume}
            disabled={saving}
            onCheckedChange={(on) => void save({ ...settings, autoResume: on })}
          />
        </SettingRow>
      </SettingsGroup>
      <UsageStopSettings settings={settings} saving={saving} onSave={(stopAt) => void save({ ...settings, stopAt })} />
      {refused && (
        <p data-testid="limit-settings-refused" className="px-3 py-2 text-sm text-danger" role="alert">
          {refused}
        </p>
      )}
    </>
  );
}
