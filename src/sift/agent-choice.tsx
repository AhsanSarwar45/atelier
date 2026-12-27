/** Which provider, account, model and effort does a part of Sift's work. */
'use client';

import { useProfiles } from '@/components/settings/account-picker';
import type { Provider } from '@/components/settings/provider-schema';
import { useProviderModels } from '@/components/settings/use-provider-models';
import { Button } from '@/components/ui/button';
import type { Agent } from '@/sift/api';
import { Pick, type Choice } from '@/sift/fields';
import type { Offer } from '@/sift/switch';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import { providerName } from '@/workbench/provider-icon';

const capital = (word: string): string => word.charAt(0).toUpperCase() + word.slice(1);
/** A provider's own word for "nothing chosen", which the fields already have. */
const real = (choices: Choice[]): Choice[] => choices.filter((one) => one.value !== 'default');

/** The provider's list, and the models Sift knows by name when it is empty. */
function models(offer: Offer | undefined, listed: Choice[]): Choice[] {
  const known = new Set(listed.map((one) => one.value.toLowerCase()));
  return [...real(listed), ...(offer?.models ?? []).filter((name) => !known.has(name)).map((name) => ({ value: name, label: capital(name) }))];
}

export function AgentChoice({ name, agent, offered, onChange }: {
  /** The part of the work, before the name of each field. */
  name?: string;
  agent: Agent;
  offered: Offer[];
  onChange: (agent: Agent) => void;
}) {
  const offer = offered.find((one) => one.provider === agent.provider);
  const provider = (agent.provider ?? null) as Provider | null;
  const list = useProviderModels(provider, agent.profile);
  const field = (what: string) => (name ? `${name} ${what}` : capital(what));
  const hasEffort = (model: string | null) => Boolean(model) && !offer?.withoutEffort.some((one) => model?.toLowerCase().includes(one));
  const efforts = real(list.efforts);
  const caption = 'mb-1 block text-xs text-t-muted';

  return (
    <div className="grid w-full grid-cols-2 gap-2 sm:grid-cols-4">
      <div>
        <span className={caption}>Provider</span>
        <Pick
          label={field('provider')}
          className="sm:w-full"
          value={agent.provider}
          choices={offered.map((one) => ({ value: one.provider, label: providerName(one.provider as Provider) }))}
          onChange={(chosen) => {
            const next = offered.find((one) => one.provider === chosen);
            onChange({ provider: chosen, profile: null, model: next?.model ?? null, effort: next?.effort ?? null });
          }}
        />
      </div>
      {provider && <Account key={provider} provider={provider} label={field('account')} caption={caption} value={agent.profile} onChange={(profile) => onChange({ ...agent, profile })} />}
      {provider && (
        <div>
          <span className={caption}>Model</span>
          <Pick
            label={field('model')}
            className="sm:w-full"
            value={agent.model}
            choices={models(offer, list.models)}
            onChange={(model) => onChange({ ...agent, model, effort: hasEffort(model) ? agent.effort : null })}
          />
        </div>
      )}
      {provider && hasEffort(agent.model) && (
        <div>
          <span className={caption}>Effort</span>
          <Pick
            label={field('effort')}
            className="sm:w-full"
            none="Default"
            value={agent.effort}
            choices={efforts.length > 0 || !agent.effort ? efforts : [{ value: agent.effort, label: capital(agent.effort) }]}
            onChange={(effort) => onChange({ ...agent, effort })}
          />
        </div>
      )}
      {list.error && (
        <p className="col-span-full flex flex-wrap items-center gap-x-2 text-xs text-t-tertiary">
          Couldn’t load the model list.
          <Button mode="link" size="inherit" aria-label="Try again: model list" onClick={list.retry}>
            Try again
          </Button>
        </p>
      )}
    </div>
  );
}

function Account({ provider, label, caption, value, onChange }: { provider: Provider; label: string; caption: string; value: string | null; onChange: (profile: string | null) => void }) {
  const { profiles } = useProfiles(provider);
  return (
    <div>
      <span className={caption}>Account</span>
      <Pick
        label={label}
        className="sm:w-full"
        value={value ?? SYSTEM_PROFILE}
        choices={(profiles ?? []).length > 0 ? (profiles ?? []).map((one) => ({ value: one.id, label: one.name })) : [{ value: value ?? SYSTEM_PROFILE, label: value ?? 'System' }]}
        onChange={(profile) => onChange(profile === SYSTEM_PROFILE ? null : profile)}
      />
    </div>
  );
}
