'use client';

import { useId } from 'react';

import { ChevronDown } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Switch } from '@/components/ui/switch';
import type { CleanupConditions, CleanupDecision } from '@/lib/api';
import { cn } from '@/lib/utils';
import { CLEANUP_FILTERS, WORKTREE_OPTIONS, selectedStates } from '@/workbench/storage-rules';

export function CleanupFields({ mode, value, onChange }: {
  mode: 'workflow' | 'worktrees' | 'chats';
  value?: CleanupConditions | null;
  onChange: (value: CleanupConditions) => void;
}) {
  const id = useId();
  const worktrees = mode !== 'chats';
  const change = (patch: CleanupConditions) => onChange({ ...value, ...patch });
  const filters = CLEANUP_FILTERS.filter(({ key }) => worktrees || key !== 'gitStates');

  const controls = (
    <div className="space-y-3">
      <div className="grid gap-3 sm:grid-cols-2">
        {mode !== 'workflow' && (
          <label className={cn('grid min-w-0 gap-1', worktrees && 'sm:col-span-2')}>
            <span className="text-xs font-medium text-t-tertiary">Workflow ID</span>
            <Input
              placeholder="All workflows"
              value={value?.workflowId ?? ''}
              onChange={(event) => change({ workflowId: event.target.value.trim() || null })}
            />
          </label>
        )}
        {filters.map((filter) => {
          const { key, label, options } = filter;
          const selected = selectedStates(filter, value, worktrees);
          const names = selected.map((state) => options[state] ?? state);
          const summary = names.length === 0 ? 'No matches'
            : names.length === Object.keys(options).length ? 'All'
            : names.length > 3 ? `${names.length} selected` : names.join(', ');
          return (
            <div key={key} className="min-w-0 space-y-1">
              <label htmlFor={id + key} className="block text-xs font-medium text-t-tertiary">{label}</label>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    id={id + key}
                    aria-describedby={id + key + '-selection'}
                    variant="outline"
                    className="w-full justify-between font-normal"
                    title={names.join(', ')}
                  >
                    <span id={id + key + '-selection'} className="truncate">{summary}</span>
                    <ChevronDown className="size-4 shrink-0 text-t-muted" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="min-w-[var(--radix-dropdown-menu-trigger-width)]">
                  {Object.entries(options).map(([state, name]) => (
                    <DropdownMenuCheckboxItem
                      key={state}
                      checked={selected.includes(state)}
                      onSelect={(event) => event.preventDefault()}
                      onCheckedChange={(checked) => change({
                        [key]: checked ? [...selected, state] : selected.filter((entry) => entry !== state),
                      })}
                    >
                      {name}
                    </DropdownMenuCheckboxItem>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          );
        })}
      </div>
      {worktrees && (
        <fieldset>
          <legend className="mb-2 text-xs font-medium text-t-tertiary">Also include</legend>
          <div className="grid gap-x-4 gap-y-2 sm:grid-cols-2">
            {(Object.keys(WORKTREE_OPTIONS) as (keyof typeof WORKTREE_OPTIONS)[]).map((key) => {
              return (
                <div key={key} className="flex items-center justify-between gap-2">
                  <label htmlFor={id + key} className="text-sm text-t-secondary">{WORKTREE_OPTIONS[key]}</label>
                  <Switch id={id + key} checked={value?.[key] ?? false} onCheckedChange={(checked) => change({ [key]: checked })} />
                </div>
              );
            })}
          </div>
        </fieldset>
      )}
      {value?.chatStates?.includes('active') && (
        <p className="text-xs text-t-muted">Cleanup skips active chats until they are idle.</p>
      )}
      {worktrees && value?.gitStates?.includes('dirty') && (
        <p className="text-xs text-warning" role="alert">Deleting a worktree discards its uncommitted changes.</p>
      )}
    </div>
  );

  if (mode === 'worktrees') return controls;
  return (
    <Collapsible>
      <CollapsibleTriggerRow>Cleanup conditions</CollapsibleTriggerRow>
      <CollapsibleContent className="pt-3">{controls}</CollapsibleContent>
    </Collapsible>
  );
}

export function WorktreeDecision({ decision, preview = false }: { decision: CleanupDecision; preview?: boolean }) {
  const action = decision.action === 'failed' ? 'Failed'
    : decision.action === 'delete' ? (preview ? 'Delete' : 'Deleted')
    : preview ? 'Keep' : 'Kept';
  return (
    <div className="min-w-0 py-1 text-xs [overflow-wrap:anywhere]">
      <div>
        <span className={cn('mr-1.5 font-medium', decision.action === 'failed' ? 'text-danger' : 'text-t-secondary')}>{action}</span>
        <span className="font-mono">{decision.path}</span>
      </div>
      <p className="text-t-muted">{decision.reason}</p>
    </div>
  );
}
