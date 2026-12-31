'use client';

/**
 * The task types a project's tasks may use (docs/tasks.md, "Task types"),
 * for the install (no project) or for one project: one line
 * for each type with a switch that enables it in this scope, and its default
 * items and skills under it. The user adds a skill from the library or removes
 * one. Agents add and edit types with `atelier task types`; the user sees each
 * change as a card in the chat and can undo it there.
 */
import { createElement, useState } from 'react';

import { ChevronDown, ListChecks, X } from 'lucide-react';

import { SettingsGroup } from '@/components/settings/section';
import { SettingIcon } from '@/components/settings/setting-icon';
import { taskTypeIcon, taskTypeName } from '@/components/settings/task-type-names';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Picker } from '@/components/ui/picker';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { tasks as tasksApi } from '@/lib/api';
import { cn } from '@/lib/utils';
import { failure } from '@/workbench/grids/cell-detail';
import { changes, useSynced } from '@/workbench/synced';
import type { TaskTypeInfo, TaskTypesListing } from '@/workbench/tasks/types';

/** The type every task can fall back on, which cannot be disabled. */
const ALWAYS_ON = 'general';

export function TaskTypesSettings({ projectId }: { projectId?: string | null }) {
  const scope = projectId ? 'project' : 'install';
  const read = useSynced<TaskTypesListing | null>(
    `taskTypes:${projectId ?? ''}`,
    changes.taskTypes(projectId),
    () => tasksApi.typesListing(projectId),
    null,
  );
  const listing = read.data;
  // A copy that fails to read again keeps what it had and keeps trying.
  const unread = read.error && !listing ? failure(read.error) : null;
  const reread = read.refetch;
  const [refused, setRefused] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const turn = async (name: string, on: boolean) => {
    setBusy(name);
    setRefused(null);
    try {
      await tasksApi.changeTypes(projectId, { action: on ? 'enable' : 'disable', scope, name });
      reread();
    } catch (e) {
      setRefused(`Couldn’t ${on ? 'enable' : 'disable'} ${taskTypeName(name)}. ${failure(e)}`);
    } finally {
      setBusy(null);
    }
  };

  const setSkills = async (name: string, skills: string[]) => {
    setBusy(name);
    setRefused(null);
    try {
      await tasksApi.changeTypes(projectId, { action: 'edit', scope, name, skills });
      reread();
    } catch (e) {
      setRefused(`Couldn’t change the skills of ${taskTypeName(name)}. ${failure(e)}`);
    } finally {
      setBusy(null);
    }
  };

  if (unread) return <ReadFailed what="Couldn’t load the task types." why={unread} onRetry={reread} />;
  if (!listing) {
    return (
      <p className="flex items-center gap-2 text-sm text-t-tertiary">
        <Spinner /> Loading…
      </p>
    );
  }
  const offInstall = new Set(listing.offInstall ?? []);
  const rows: Array<{ type: TaskTypeInfo | null; name: string; on: boolean }> = [
    ...listing.types.map((type) => ({ type, name: type.name, on: true })),
    ...(listing.off ?? []).map((name) => ({ type: null, name, on: false })),
  ];
  return (
    <SettingsGroup title="Task types" data-testid="task-types-settings">
      {refused && <div role="alert" className="px-3 py-2 text-sm text-destructive">{refused}</div>}
      {rows.map(({ type, name, on }) => (
        <TypeRow
          key={name}
          name={name}
          type={type}
          on={on}
          locked={name === ALWAYS_ON || (scope === 'project' && offInstall.has(name))}
          disabledForAll={scope === 'project' && offInstall.has(name)}
          library={listing.library ?? []}
          busy={busy}
          onSwitch={(next) => void turn(name, next)}
          onSkills={(skills) => void setSkills(name, skills)}
        />
      ))}
    </SettingsGroup>
  );
}

/** One type on one line; its description, default items and skills open under it. */
function TypeRow({
  name,
  type,
  on,
  locked,
  disabledForAll,
  library,
  busy,
  onSwitch,
  onSkills,
}: {
  name: string;
  /** Null for a disabled type, which the server names and does not describe. */
  type: TaskTypeInfo | null;
  on: boolean;
  locked: boolean;
  disabledForAll: boolean;
  library: NonNullable<TaskTypesListing['library']>;
  /** The type a change is being saved for. */
  busy: string | null;
  onSwitch: (on: boolean) => void;
  onSkills: (skills: string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const label = taskTypeName(name);
  const items = type?.items ?? [];
  const skills = type?.skills ?? [];
  const addable = library.filter((skill) => !skills.includes(skill.id)).map((skill) => ({ value: skill.id, label: skill.id, hint: skill.description }));
  // On a phone the description has the lines under the name, rather than the few letters left beside it.
  const about = (
    <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-0.5">
      <span aria-hidden="true" className="shrink-0 text-t-muted [&>svg]:size-4">{createElement(taskTypeIcon(name))}</span>
      <span className={cn('shrink-0 text-sm font-medium', on ? 'text-t-secondary' : 'text-t-tertiary')}>{label}</span>
      {type?.custom && <Badge variant="secondary" size="sm">Custom</Badge>}
      <span className="min-w-0 text-xs text-t-muted max-sm:basis-full max-sm:pl-7 sm:flex-1 sm:truncate">{disabledForAll ? 'Disabled for all projects' : type?.description}</span>
    </span>
  );
  return (
    <Collapsible open={open} onOpenChange={setOpen} data-setting data-testid="task-type-row" data-name={name} data-on={on ? 'yes' : 'no'} className="px-3 py-2">
      <div className="flex min-h-7 items-center gap-3">
        {type ? (
          <CollapsibleTrigger className="flex min-w-0 flex-1 items-center gap-3 rounded-md text-left" aria-label={`${label} details`}>
            {about}
            <ChevronDown aria-hidden="true" className={cn('size-4 shrink-0 text-t-muted transition-transform', open && 'rotate-180')} />
          </CollapsibleTrigger>
        ) : (
          <div className="flex min-w-0 flex-1 items-center gap-3">{about}</div>
        )}
        {busy === name && <Spinner size="2xs" />}
        <Switch aria-label={label} checked={on} disabled={locked || busy !== null} onCheckedChange={onSwitch} />
      </div>
      {type && (
        <CollapsibleContent className="space-y-3 pb-1 pl-7 pt-2">
          {type.description && <p className="text-xs text-t-tertiary max-sm:hidden">{type.description}</p>}
          {items.length > 0 && (
            <div>
              <h3 className="flex items-center gap-1.5 text-xs font-medium text-t-secondary"><ListChecks aria-hidden="true" className="size-3.5 text-t-muted" />Default items</h3>
              <ul className="mt-1 list-disc space-y-0.5 pl-5 text-xs text-t-secondary" aria-label={`${label} default items`}>
                {items.map((item) => <li key={item.id}>{item.text}</li>)}
              </ul>
            </div>
          )}
          <div>
            <h3 className="flex items-center gap-1.5 text-xs font-medium text-t-secondary"><SettingIcon name="Skills" className="[&>svg]:size-3.5" />Skills</h3>
            <div className="mt-1 flex flex-wrap items-center gap-1.5">
              {skills.length > 0 && (
                <ul className="flex flex-wrap gap-1.5" aria-label={`${label} skills`}>
                  {skills.map((skill) => (
                    <li key={skill}>
                      <Badge variant="secondary" size="sm" className="gap-0.5 pr-0.5">
                        <span className="font-mono">{skill}</span>
                        <Button
                          variant="ghost"
                          mode="icon"
                          size="2xs"
                          data-reach="own"
                          aria-label={`Remove ${skill} from ${label}`}
                          disabled={busy !== null}
                          onClick={() => onSkills(skills.filter((kept) => kept !== skill))}
                        >
                          <X />
                        </Button>
                      </Badge>
                    </li>
                  ))}
                </ul>
              )}
              {addable.length > 0 && (
                <Picker
                  appearance="inline"
                  className="w-auto text-t-secondary"
                  label={`Add a skill to ${label}`}
                  placeholder="Add a skill"
                  searchPlaceholder="Search skills"
                  value=""
                  choices={addable}
                  disabled={busy !== null}
                  onChange={(skill) => onSkills([...skills, skill])}
                />
              )}
            </div>
          </div>
        </CollapsibleContent>
      )}
    </Collapsible>
  );
}
