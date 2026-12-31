/**
 * The agent a workflow's runs start their chats on (docs/designs/workflows.md):
 * a provider and account, a model and an effort. The editor sets the
 * workflow's own; the Run dialog starts from it and may pick another.
 */
'use client';

import { providerCan } from '@/workbench/providers';

import { AgentPicker, useAgentProviders } from './agent-picker';

export interface WorkflowAgent {
  provider: string;
  profile_id?: string;
  model?: string;
  effort?: string;
}

export function WorkflowAgentPicker({ testId, agent, onChange, projectPath }: {
  testId: string;
  agent: WorkflowAgent | undefined;
  onChange: (agent: WorkflowAgent | undefined) => void;
  projectPath: string;
}) {
  const { options } = useAgentProviders((p) => providerCan([p], p.provider, 'accounts'), agent?.provider);
  return (
    <AgentPicker
      testId={testId}
      value={{ provider: agent?.provider ?? null, profile: agent?.profile_id ?? null, model: agent?.model ?? null, effort: agent?.effort ?? null }}
      providers={options}
      projectPath={projectPath}
      onChange={({ provider, profile, model, effort }) =>
        onChange(provider ? { provider, profile_id: profile ?? undefined, model: model ?? undefined, effort: effort ?? undefined } : undefined)
      }
    />
  );
}
