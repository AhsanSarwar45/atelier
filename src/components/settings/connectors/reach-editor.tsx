/**
 * The accounts a connector is given to, each with its own list of projects.
 * One list on every sheet: before connecting it changes a draft, afterwards it
 * changes the connector.
 */
'use client';

import { useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';

import { ChevronDown, Folder, Plus, Search, Users } from 'lucide-react';

import { SheetHeading } from '@/components/settings/connectors/access-control';
import { AccountName, useAccountName } from '@/components/settings/connectors/parts';
import { ALL_PROJECTS, accountKey, isIn, projectsOf, projectsSummary, takesNewProjects, withNewProjects, withProject } from '@/components/settings/connectors/reach';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import type { ConnectorAccountChoice, ConnectorProject, ConnectorProjects, ConnectorReach } from '@/workbench/connectors';

/** More projects than this can be filtered. */
const FILTERED_FROM = 9;

export function ReachEditor({
  reach,
  newAccounts,
  accounts,
  projects,
  onAccount,
  onNewAccounts,
}: {
  reach: ConnectorReach[];
  newAccounts: boolean;
  accounts: ConnectorAccountChoice[];
  projects: ConnectorProject[];
  /** `null` takes the connector from the account. */
  onAccount: (account: ConnectorAccountChoice, projects: ConnectorProjects | null) => void;
  onNewAccounts: (on: boolean) => void;
}) {
  const heading = useId();
  const nameOf = useAccountName();
  // An account that is ticked again gets the projects it had.
  const before = useRef(new Map<string, ConnectorProjects>());

  return (
    <section className="space-y-2" aria-labelledby={heading}>
      <SheetHeading id={heading} icon={Users}>
        Accounts and their projects
      </SheetHeading>
      <div className="divide-y divide-border/40 rounded-md border border-border/60" data-testid="connector-accounts">
        {accounts.map((account) => {
          const key = accountKey(account);
          const its = projectsOf(reach, account);
          return (
            <div key={key} className="flex min-h-11 items-center gap-2 pr-2" data-testid={`connector-account-${key}`}>
              <TickRow
                checked={its !== null}
                onChange={(on) => {
                  if (its) before.current.set(key, its);
                  onAccount(account, on ? before.current.get(key) ?? ALL_PROJECTS : null);
                }}
                className="min-w-0 flex-1 px-3 py-2"
              >
                <AccountName account={account} />
              </TickRow>
              {its && <ProjectMenu name={nameOf(account)} value={its} projects={projects} onChange={(next) => onAccount(account, next)} />}
            </div>
          );
        })}
        <TickRow checked={newAccounts} onChange={onNewAccounts} className="min-h-11 px-3 py-2" testId="connector-new-accounts">
          <Plus className="size-4 shrink-0 text-t-muted" aria-hidden="true" />
          <span className="truncate">New accounts</span>
        </TickRow>
      </div>
    </section>
  );
}

/** A tick with its words. The whole line is pressed. */
export function TickRow({ checked, onChange, className = '', testId, children }: { checked: boolean; onChange: (on: boolean) => void; className?: string; testId?: string; children: ReactNode }) {
  return (
    <label className={`flex cursor-pointer items-center gap-2.5 text-sm text-t-secondary ${className}`}>
      {/* The line is the target, so the tick needs no reach of its own. */}
      <Checkbox className="before:hidden" checked={checked} onCheckedChange={(on) => onChange(on === true)} data-testid={testId} />
      {children}
    </label>
  );
}

function ProjectMenu({ name, value, projects, onChange }: { name: string; value: ConnectorProjects; projects: ConnectorProject[]; onChange: (projects: ConnectorProjects) => void }) {
  const [query, setQuery] = useState('');
  const summary = projectsSummary(value, projects);
  const wanted = query.trim().toLowerCase();
  const shown = wanted ? projects.filter((project) => project.name.toLowerCase().includes(wanted)) : projects;

  return (
    // Modal, so that its list scrolls inside a dialog, which takes the wheel for itself.
    <Popover modal onOpenChange={(open) => open && setQuery('')}>
      <PopoverTrigger asChild>
        <Button variant="outline" size="sm" className="max-w-[55%] shrink-0 justify-between font-normal max-md:border-transparent max-md:bg-transparent max-md:text-t-tertiary" aria-label={`Projects of ${name}: ${summary}`} data-testid="connector-projects">
          <Folder className="max-md:hidden" aria-hidden="true" />
          <span className="truncate">{summary}</span>
          <ChevronDown className="opacity-60" aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-64 max-w-[calc(100vw-2rem)] p-1" onKeyDown={moveFocus} data-testid="connector-projects-menu">
        {projects.length >= FILTERED_FROM && (
          <Input
            size="sm"
            containerClassName="mb-1"
            start={<Search />}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter projects"
            aria-label="Filter projects"
          />
        )}
        <div className="max-h-64 overflow-y-auto" role="group" aria-label={`Projects of ${name}`}>
          {shown.map((project) => (
            <TickRow key={project.id} checked={isIn(value, project.id)} onChange={(on) => onChange(withProject(value, project.id, on))} className={MENU_ROW} testId={`connector-project-${project.id}`}>
              <Folder className="size-4 shrink-0 text-t-muted" aria-hidden="true" />
              <span className="truncate">{project.name}</span>
            </TickRow>
          ))}
          {wanted && shown.length === 0 && <p className="px-2 py-2 text-sm text-t-muted">No projects found</p>}
        </div>
        <div className="mt-1 border-t border-border/40 pt-1">
          <TickRow checked={takesNewProjects(value)} onChange={(on) => onChange(withNewProjects(value, on, projects))} className={MENU_ROW} testId="connector-new-projects">
            <Plus className="size-4 shrink-0 text-t-muted" aria-hidden="true" />
            <span className="truncate">New projects</span>
          </TickRow>
        </div>
      </PopoverContent>
    </Popover>
  );
}

const MENU_ROW = 'min-h-9 rounded px-2 py-1.5 hover:bg-accent [@media(pointer:coarse)]:min-h-11';

/** The arrow keys go from tick to tick, as in a menu. */
function moveFocus(event: KeyboardEvent<HTMLElement>) {
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (!step) return;
  const stops = [...event.currentTarget.querySelectorAll<HTMLElement>('input, [role="checkbox"]')];
  const next = stops[stops.indexOf(document.activeElement as HTMLElement) + step];
  if (!next) return;
  event.preventDefault();
  next.focus();
}
