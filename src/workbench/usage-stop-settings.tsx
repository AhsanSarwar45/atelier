/**
 * The usage level at which each account stops every chat on it, so usage past
 * that level, paid extra usage included, is never spent by accident
 * (server/src/workbench/usage_stop.rs, docs/designs/stop-at-usage-limit.md).
 *
 * One block per account: a switch, a slider for the level, and the account's
 * live usage windows with a marker where it stops. A bar
 * turns amber within ten points of the level and red at it, the same points
 * the server reads at more often and stops at.
 */
'use client';

import { useEffect, useState } from 'react';

import { SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Progress } from '@/components/ui/progress';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { request, type LimitSettings } from '@/lib/api';
import { accountLabel } from '@/workbench/account-name';
import { useAccounts } from '@/workbench/agent-choice';
import { usePlanUsage } from '@/workbench/live';
import { percentReads, untilReads, type PlanUsage, type PlanWindow } from '@/workbench/plan-usage';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { providersThatCan, useProviders } from '@/workbench/providers';

/** The lowest level the server takes. */
export const LOWEST_STOP = 10;
/** The level a newly switched-on account stops at: the plan's own limit. */
export const DEFAULT_STOP = 100;
/** How far under the level a bar warns. The server reads more often there. */
const NEAR = 10;

type Account = { key: string; provider: Provider; profile: string | null; label: string };

/** The highest figure among a reading's windows, or null when it has none. */
function fullest(windows: PlanWindow[]): number | null {
  const figures = windows.map((w) => w.percent).filter((p): p is number => p !== null);
  return figures.length ? Math.max(...figures) : null;
}

function windowsOf(usage: PlanUsage): PlanWindow[] {
  return usage.available ? usage.windows.filter((w) => w.percent !== null) : [];
}

function tone(percent: number, level: number): 'default' | 'warning' | 'danger' {
  if (percent >= level) return 'danger';
  if (percent >= level - NEAR) return 'warning';
  return 'default';
}

export function UsageStopSettings({
  settings,
  saving,
  onSave,
}: {
  settings: LimitSettings;
  saving: boolean;
  onSave: (stopAt: Record<string, number>) => void;
}) {
  const accounts = useAccounts();
  // An account can be stopped only at a limit the provider tells.
  const listed: Account[] = providersThatCan(useProviders(), 'usageLimits').flatMap(({ provider, name }) => {
    const profiles = accounts[provider]?.length
      ? accounts[provider]!
      : [{ id: SYSTEM_PROFILE, provider, name, system: true }];
    return profiles.map((profile) => ({
      key: `${provider}/${profile.id}`,
      provider,
      profile: profile.id === SYSTEM_PROFILE ? null : profile.id,
      label: profiles.length > 1 ? `${name} · ${accountLabel(profile)}` : name,
    }));
  });
  const setLevel = (key: string, level: number | null) => {
    const { [key]: _gone, ...rest } = settings.stopAt;
    onSave(level === null ? rest : { ...rest, [key]: level });
  };

  return (
    <SettingsGroup
      title="Stop at a usage level"
      description="Stops every chat, worker and watcher on the account."
      data-testid="limit-stop-settings"
    >
      {listed.map((account) => (
        <AccountStop
          key={account.key}
          account={account}
          level={settings.stopAt[account.key] ?? null}
          stopped={settings.stopped.includes(account.key)}
          saving={saving}
          onLevel={(level) => setLevel(account.key, level)}
        />
      ))}
    </SettingsGroup>
  );
}

function AccountStop({
  account,
  level,
  stopped,
  saving,
  onLevel,
}: {
  account: Account;
  level: number | null;
  stopped: boolean;
  saving: boolean;
  onLevel: (level: number | null) => void;
}) {
  const usage = usePlanUsage(account.provider, account.profile);
  const on = level !== null;
  // The page's usage stream carries readings only for accounts something asked
  // about, so ask once for each account with a level.
  useEffect(() => {
    if (!on) return;
    const params = new URLSearchParams({ provider: account.provider });
    if (account.profile) params.set('profile', account.profile);
    request(`/api/workbench/usage?${params}`).catch(() => {});
  }, [on, account.provider, account.profile]);
  const windows = windowsOf(usage);
  const top = fullest(windows);
  const id = `limit-stop-${account.key}`;

  return (
    <div data-testid={`limit-stop-account-${account.key}`} className="px-3 py-3">
      <div className="flex min-h-8 items-center gap-2">
        <span aria-hidden className="shrink-0">
          <ProviderIcon provider={account.provider} />
        </span>
        <label htmlFor={id} className="min-w-0 truncate text-sm font-medium text-t-secondary">
          {account.label}
        </label>
        <span className="ml-auto flex shrink-0 items-center gap-2">
          {on && <Status level={level} stopped={stopped} top={top} testId={`limit-stop-status-${account.key}`} />}
          <Switch
            id={id}
            data-testid={id}
            checked={on}
            disabled={saving}
            onCheckedChange={(next) => onLevel(next ? DEFAULT_STOP : null)}
          />
        </span>
      </div>
      {on && (
        <div className="mt-3 space-y-3 sm:pl-6">
          <LevelPicker account={account} level={level} saving={saving} onLevel={onLevel} />
          <Windows windows={windows} level={level} />
        </div>
      )}
    </div>
  );
}

function Status({ level, stopped, top, testId }: { level: number; stopped: boolean; top: number | null; testId: string }) {
  if (stopped) {
    return (
      <Badge data-testid={testId} data-status="stopped" variant="destructive" size="sm">
        Stopped
      </Badge>
    );
  }
  if (top !== null && top >= level - NEAR) {
    return (
      <Badge data-testid={testId} data-status="near" variant="warning" size="sm">
        Near {level}%
      </Badge>
    );
  }
  return (
    <Badge data-testid={testId} data-status="watching" variant="outline" size="sm">
      Stops at {level}%
    </Badge>
  );
}

/** How long the slider rests before its level is saved. */
const SAVE_AFTER_MS = 400;

function LevelPicker({
  account,
  level,
  saving,
  onLevel,
}: {
  account: Account;
  level: number;
  saving: boolean;
  onLevel: (level: number) => void;
}) {
  const [draft, setDraft] = useState(level);
  useEffect(() => setDraft(level), [level]);
  // Saved once the slider rests, not on every step of a drag.
  useEffect(() => {
    if (draft === level) return;
    const timer = window.setTimeout(() => onLevel(draft), SAVE_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [draft, level, onLevel]);
  const id = `limit-stop-level-${account.key}`;

  return (
    <div className="flex items-center gap-3">
      <label htmlFor={id} className="shrink-0 text-xs text-t-muted">
        Stop at
      </label>
      <Slider
        id={id}
        data-testid={id}
        min={LOWEST_STOP}
        max={100}
        step={1}
        value={draft}
        disabled={saving && draft === level}
        onChange={(e) => setDraft(Number(e.target.value))}
        aria-valuetext={`${draft}%`}
        className="min-w-0 flex-1"
      />
      <output
        htmlFor={id}
        data-testid={`limit-stop-value-${account.key}`}
        className="w-12 shrink-0 text-right font-mono text-sm tabular-nums text-t-primary"
      >
        {draft}%
      </output>
    </div>
  );
}

function Windows({ windows, level }: { windows: PlanWindow[]; level: number }) {
  if (windows.length === 0) {
    return <p className="text-xs text-t-muted">No usage reading yet</p>;
  }
  const now = new Date();
  return (
    <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
      {windows.map((w) => {
        const percent = w.percent ?? 0;
        const until = untilReads(w.resetsAt, now);
        return (
          <div key={w.key} data-testid="limit-stop-window" data-window={w.key} data-percent={percent} data-level={level}>
            <div className="flex items-baseline gap-2 text-xs">
              <span className="truncate text-t-secondary">{w.label}</span>
              <span className="ml-auto font-mono text-t-primary">{percentReads(w.percent)}</span>
            </div>
            <div className="relative mt-1">
              <Progress
                size="sm"
                tone={tone(percent, level)}
                value={Math.min(100, Math.max(0, percent))}
                aria-label={`${w.label} used`}
              />
              {/* Where the account stops. */}
              <span
                aria-hidden
                data-testid="limit-stop-marker"
                className="absolute -top-1 -bottom-1 w-0.5 -translate-x-1/2 rounded-full bg-foreground/80"
                style={{ left: `${level}%` }}
              />
            </div>
            <p className="mt-1 text-[11px] text-t-muted">{until ? `Resets in ${until}` : 'No reset time given'}</p>
          </div>
        );
      })}
    </div>
  );
}
