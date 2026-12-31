/**
 * Which agent does a piece of work: a provider, its account, a model and an
 * effort. Every settings page that asks this draws this picker, so the fields,
 * their order and what an unset one means are the same everywhere.
 *
 * A field left unset says what is used instead: the provider used when none is
 * chosen, and the account's own default model and effort when they are known.
 */
'use client';

import { useEffect, useState, type ReactNode } from 'react';

import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { readDefaults } from '@/components/settings/provider-settings-api';
import { SettingRow } from '@/components/settings/section';
import { SettingIcon } from '@/components/settings/setting-icon';
import { useProviderModels } from '@/components/settings/use-provider-models';
import { Button } from '@/components/ui/button';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { useFieldIds } from '@/hooks/use-field-ids';
import type { ProviderDefaultsReply } from '@/workbench/model-rows';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { providerCan, providerName, useProviders, type ProviderInfo } from '@/workbench/providers';

export interface AgentValue {
  provider: Provider | null;
  /** The account; null is the system one. */
  profile: string | null;
  model: string | null;
  effort: string | null;
}

export interface AgentOption {
  value: string;
  label: string;
}

/** A Select's value for "nothing chosen", because Radix does not take "". */
const UNSET = '__unset__';

/** "Provider default", and the value that is when it is known. */
export const providerDefault = (value?: string | null) => (value ? `Provider default (${value})` : 'Provider default');

/** The option for no provider, naming the one that is used then. */
export const automatic = (used: ProviderInfo | undefined) => (used ? `Automatic (${used.name})` : 'Automatic');

/** The installed providers that pass `able`, and `stored`, which may no longer. */
export function useAgentProviders(able: (provider: ProviderInfo) => boolean, stored?: string | null): { options: AgentOption[]; first: ProviderInfo | undefined } {
  const providers = useProviders();
  const can = providers.filter((p) => p.available && able(p));
  const listed = stored ? providers.filter((p) => p.provider === stored || can.includes(p)) : can;
  return { options: listed.map(({ provider, name }) => ({ value: provider, label: name })), first: can[0] };
}

/** The account's saved model and effort. */
function useAccountDefaults(provider: Provider | null, profile: string | null, known?: ProviderDefaultsReply | null) {
  const [read, setRead] = useState<{ of: string; is: ProviderDefaultsReply } | null>(null);
  const key = `${provider} ${profile}`;
  const skip = !provider || known !== undefined;
  useEffect(() => {
    if (skip) return;
    let live = true;
    readDefaults(provider!, { kind: 'account', profileId: profile ?? undefined })
      .then((is) => live && setRead({ of: key, is }))
      // The option then says "Provider default" without its value.
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [skip, provider, profile, key]);
  return known !== undefined ? known : read?.of === key ? read.is : null;
}

function Choose({ id, testId, label, value, options, unset, onChange, className }: {
  id: string;
  testId: string;
  label: string;
  value: string | null;
  options: { value: string; label: string; icon?: ReactNode }[];
  /** What choosing nothing is called; without it, something has to be chosen. */
  unset?: string;
  onChange: (value: string | null) => void;
  className: string;
}) {
  // A value that is no longer offered is still in use, so it is still shown.
  const listed = value && !options.some((o) => o.value === value) ? [...options, { value, label: value }] : options;
  return (
    <Select value={value ?? (unset ? UNSET : '')} onValueChange={(next) => next && onChange(next === UNSET ? null : next)}>
      <SelectTrigger id={id} aria-label={label} className={className} data-testid={testId}>
        <SelectValue placeholder="Select" />
      </SelectTrigger>
      <SelectContent>
        {unset && <SelectItem value={UNSET}>{unset}</SelectItem>}
        {listed.map((option) => (
          <SelectItem key={option.value} value={option.value}>
            {'icon' in option && option.icon ? (
              <span className="flex items-center gap-2">
                <span aria-hidden="true">{option.icon}</span>
                {option.label}
              </span>
            ) : (
              option.label
            )}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function Field({ grid, label, htmlFor, children }: { grid: boolean; label: string; htmlFor?: string; children: ReactNode }) {
  if (!grid) return <SettingRow label={label} htmlFor={htmlFor}>{children}</SettingRow>;
  return (
    <div className="min-w-0">
      <span className="mb-1 flex items-center gap-1.5 text-xs text-t-muted">
        <SettingIcon name={label} className="[&>svg]:size-3.5" />
        {label}
      </span>
      {children}
    </div>
  );
}

export function AgentPicker({ testId, name, value, onChange, providers, unset, layout = 'rows', projectPath, defaults, withoutModel = false, required = [], models: known = [], hasEffort = () => true }: {
  /** Starts the test id of each field: `<testId>-provider`, `<testId>-model`, `<testId>-effort`. */
  testId: string;
  /** The work the agent does, which starts each field's accessible name. */
  name?: string;
  value: AgentValue;
  /** A new provider comes with its account, model and effort unset. */
  onChange: (value: AgentValue) => void;
  providers: AgentOption[];
  /** What no provider is called; without it, one has to be chosen. */
  unset?: string;
  /** `rows` is a row for each field of a group; `grid` puts them side by side. */
  layout?: 'rows' | 'grid';
  /** The project whose own settings may limit the models. */
  projectPath?: string;
  /** The account's defaults, when the caller already holds them. */
  defaults?: ProviderDefaultsReply | null;
  /** The provider keeps no model or effort to choose. */
  withoutModel?: boolean;
  /** Fields that cannot be left unset. */
  required?: 'model'[];
  /** Models offered besides the ones the provider lists. */
  models?: AgentOption[];
  /** Whether a model takes an effort. */
  hasEffort?: (model: string | null) => boolean;
}) {
  const fieldId = useFieldIds();
  const all = useProviders();
  const { provider, profile, model, effort } = value;
  const offered = useProviderModels(withoutModel ? null : provider, profile, projectPath, model);
  const { profiles } = useProfiles(providerCan(all, provider, 'accounts') ? provider : null);
  const saved = useAccountDefaults(provider, profile, defaults);

  const grid = layout === 'grid';
  const width = grid ? 'w-full' : 'w-full sm:w-64';
  const called = (field: string) => (name ? `${name} ${field}` : field.charAt(0).toUpperCase() + field.slice(1));
  // The list has a row of its own for "nothing chosen", which these fields already have.
  const real = (options: AgentOption[]) => options.filter((o) => o.value !== 'default');
  const listed = real(offered.models);
  const lower = new Set(listed.map((o) => o.value.toLowerCase()));
  const models = [...listed, ...known.filter((o) => !lower.has(o.value.toLowerCase()))];
  const effortName = saved?.effort ? (offered.efforts.find((e) => e.value === saved.effort)?.label ?? saved.effort) : null;

  const fields = (
    <>
      <Field grid={grid} label="Provider" htmlFor={fieldId('provider')}>
        <Choose
          id={fieldId('provider')}
          testId={`${testId}-provider`}
          label={called('provider')}
          className={width}
          value={provider}
          options={(provider && !providers.some((p) => p.value === provider) ? [...providers, { value: provider, label: providerName(all, provider) }] : providers).map((p) => ({
            ...p,
            icon: <ProviderIcon provider={p.value} className="size-3.5" />,
          }))}
          unset={unset}
          onChange={(next) => onChange({ provider: next, profile: null, model: null, effort: null })}
        />
      </Field>
      {provider && profiles && (
        <Field grid={grid} label="Account">
          <AccountPicker
            provider={provider}
            profiles={profiles}
            value={profile}
            label={called('account')}
            className={width}
            onChange={(next) => onChange({ provider, profile: next === SYSTEM_PROFILE ? null : next, model, effort })}
          />
        </Field>
      )}
      {provider && !withoutModel && (
        <Field grid={grid} label="Model" htmlFor={fieldId('model')}>
          <Choose
            id={fieldId('model')}
            testId={`${testId}-model`}
            label={called('model')}
            className={width}
            value={model}
            options={models}
            unset={required.includes('model') ? undefined : providerDefault(saved?.defaultModel?.displayName)}
            onChange={(next) => onChange({ ...value, model: next, effort: hasEffort(next) ? effort : null })}
          />
        </Field>
      )}
      {provider && !withoutModel && hasEffort(model) && (
        <Field grid={grid} label="Effort" htmlFor={fieldId('effort')}>
          <Choose
            id={fieldId('effort')}
            testId={`${testId}-effort`}
            label={called('effort')}
            className={width}
            value={effort}
            options={real(offered.efforts)}
            unset={providerDefault(effortName)}
            onChange={(next) => onChange({ ...value, effort: next })}
          />
        </Field>
      )}
      {offered.reason && <p className={grid ? 'col-span-full text-xs text-t-tertiary' : 'px-3 py-2 text-xs text-t-tertiary'}>{offered.reason}</p>}
      {offered.error && (
        <p className={grid ? 'col-span-full flex flex-wrap items-center gap-x-2 text-xs text-t-tertiary' : 'flex flex-wrap items-center gap-x-2 px-3 py-2 text-xs text-t-tertiary'}>
          Couldn’t load the model list.
          <Button mode="link" size="inherit" aria-label="Try again: model list" onClick={offered.retry}>
            Try again
          </Button>
        </p>
      )}
    </>
  );
  return grid ? <div className="grid w-full grid-cols-2 gap-2 sm:grid-cols-4">{fields}</div> : fields;
}
