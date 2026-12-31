/** Which provider, account, model and effort does a part of Sift's work. */
'use client';

import { AgentPicker } from '@/components/settings/agent-picker';
import type { Agent } from '@/sift/api';
import type { Offer } from '@/sift/switch';
import { providerName, useProviders } from '@/workbench/providers';

const capital = (word: string): string => word.charAt(0).toUpperCase() + word.slice(1);

export function AgentChoice({ name, agent, offered, onChange }: {
  /** The part of the work, before the name of each field. */
  name?: string;
  agent: Agent;
  offered: Offer[];
  onChange: (agent: Agent) => void;
}) {
  const providers = useProviders();
  const offer = offered.find((one) => one.provider === agent.provider);
  return (
    <AgentPicker
      testId={`sift-${(name ?? 'agent').toLowerCase()}`}
      name={name}
      layout="grid"
      value={agent}
      providers={offered.map((one) => ({ value: one.provider, label: providerName(providers, one.provider) }))}
      // Sift does no work on a model nobody chose.
      required={['model']}
      models={(offer?.models ?? []).map((model) => ({ value: model, label: capital(model) }))}
      hasEffort={(model) => Boolean(model) && !offer?.withoutEffort.some((one) => model?.toLowerCase().includes(one))}
      onChange={(next) => {
        if (next.provider === agent.provider) return onChange(next);
        // Sift chooses the model and effort a new provider starts with.
        const other = offered.find((one) => one.provider === next.provider);
        onChange({ ...next, model: other?.model ?? null, effort: other?.effort ?? null });
      }}
    />
  );
}
