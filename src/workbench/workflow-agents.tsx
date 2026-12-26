/**
 * A workflow's agents under their phases, drawn in the pane its row opens
 * (Claude's `Workflow` tool). Each agent is the card every subagent has, and
 * opens onto its own transcript.
 */
'use client';

import { useId } from 'react';

import { Bot, Clock, Coins, Cpu } from 'lucide-react';

import { Tooltip } from '@/components/ui/tooltip';
import { AgentCard, CardList, CardStat } from '@/workbench/agent-card';
import { chatState, subagentState } from '@/workbench/chat-state';
import type { SubagentRow } from '@/workbench/fold';
import { modelName } from '@/workbench/model-mode-chips';
import type { WorkflowAgent } from '@/workbench/protocol';
import { agentsDone, forHowLong, isOver, liveSeconds, spend } from '@/workbench/subagent-panel';

const QUEUED = chatState({ state: 'dormant', label: 'Queued', since: null });

/** One of a workflow's agents as a row, so it reads like any other subagent. */
export function agentRow(agent: WorkflowAgent, run: SubagentRow): SubagentRow {
  const over = agent.state === 'done' || agent.state === 'failed';
  return {
    id: agent.id ?? '',
    toolCallId: null,
    kind: 'subagent',
    what: agent.label || 'Agent',
    agentType: null,
    model: agent.model,
    // Nothing runs on after its workflow: an agent left unfinished was stopped.
    state: agent.state === 'done' || agent.state === 'failed' ? agent.state : isOver(run.state) ? 'stopped' : 'running',
    startedAt: agent.startedAt ?? 0,
    seconds: agent.seconds,
    tokens: agent.tokens,
    calls: agent.calls,
    doing: over ? null : agent.doing,
    result: agent.result,
    relayed: [],
  };
}

/** Whether how long it ran is known: Claude gives no duration for an agent stopped midway. */
export function timed(row: SubagentRow): boolean {
  return row.startedAt > 0 && (row.state !== 'stopped' || row.seconds > 0);
}

/** The agents by phase, in order. Those outside any phase come last. */
function byPhase({ phases, agents }: NonNullable<SubagentRow['workflow']>): { title: string; agents: WorkflowAgent[] }[] {
  const groups = phases.map((phase) => ({
    title: phase.title || `Phase ${phase.index}`,
    agents: agents.filter((agent) => agent.phase === phase.index),
  }));
  const known = new Set<number | null>(phases.map((phase) => phase.index));
  const rest = agents.filter((agent) => !known.has(agent.phase));
  if (rest.length > 0) groups.push({ title: groups.length > 0 ? 'Other agents' : 'Agents', agents: rest });
  return groups;
}

const none = (run: SubagentRow): string => (isOver(run.state) ? 'No agents' : 'No agents yet');

export function WorkflowAgents({ run, now, onOpen }: { run: SubagentRow; now: number; onOpen: (id: string) => void }) {
  if (!run.workflow || run.workflow.agents.length === 0) {
    return <p className="text-center text-xs text-muted-foreground">{none(run)}</p>;
  }
  return (
    <div className="flex min-w-0 flex-col gap-4">
      {byPhase(run.workflow).map((phase, index) => (
        <Phase key={index} title={phase.title} agents={phase.agents} run={run} now={now} onOpen={onOpen} />
      ))}
    </div>
  );
}

function Phase({
  title,
  agents,
  run,
  now,
  onOpen,
}: {
  title: string;
  agents: WorkflowAgent[];
  run: SubagentRow;
  now: number;
  onOpen: (id: string) => void;
}) {
  const heading = useId();
  const rows = agents.map((agent, index) => ({ agent, key: agent.id ?? `queued-${index}` }));
  return (
    <section data-testid="workflow-phase" className="min-w-0">
      <div className="mb-1.5 flex items-baseline justify-between gap-2 text-[11px] text-muted-foreground">
        <h3 id={heading} className="min-w-0 truncate font-medium uppercase tracking-wide">
          {title}
        </h3>
        <span className="shrink-0 font-mono">{agents.length > 0 ? agentsDone(agents) : none(run)}</span>
      </div>
      {rows.length > 0 && (
        <div role="list" aria-labelledby={heading} className="flex min-w-0 flex-col gap-1.5">
          <CardList
            rows={rows}
            keyOf={(row) => row.key}
            draw={({ agent, key }) => <WorkflowAgentCard key={key} agent={agent} run={run} now={now} onOpen={onOpen} />}
          />
        </div>
      )}
    </section>
  );
}

function WorkflowAgentCard({
  agent,
  run,
  now,
  onOpen,
}: {
  agent: WorkflowAgent;
  run: SubagentRow;
  now: number;
  onOpen: (id: string) => void;
}) {
  const row = agentRow(agent, run);
  const over = isOver(row.state);
  const model = modelName(row.model);
  const { id } = agent;
  // One still waiting for a free slot has no transcript to open.
  const started = agent.startedAt !== null;
  return (
    <AgentCard
      kind="workflow-agent"
      kindLabel="agent"
      icon={<Bot className="h-3.5 w-3.5" aria-hidden="true" />}
      name={row.what}
      openLabel={`Open ${row.what}`}
      openTestId={id ? `workflow-agent-open-${id}` : undefined}
      onOpen={id && started ? () => onOpen(id) : undefined}
      quiet={over}
      stats={
        <>
          {model && (
            <CardStat icon={Cpu} tip={row.model ?? undefined} shrink>
              {model}
            </CardStat>
          )}
          {timed(row) && (
            <CardStat icon={Clock}>{forHowLong(liveSeconds(row, now))}</CardStat>
          )}
          {started && (
            <CardStat icon={Coins} tip={`${row.tokens.toLocaleString()} tokens over ${row.calls} call${row.calls === 1 ? '' : 's'}`}>
              {spend(row.tokens)}
            </CardStat>
          )}
          {row.calls > 0 && (
            <CardStat>
              {row.calls} call{row.calls === 1 ? '' : 's'}
            </CardStat>
          )}
        </>
      }
      state={started || over ? subagentState(row, []) : QUEUED}
      after={
        over &&
        row.result && (
          <Tooltip label={row.result}>
            <p className="line-clamp-2 text-[11px] text-muted-foreground">{row.result}</p>
          </Tooltip>
        )
      }
    />
  );
}
