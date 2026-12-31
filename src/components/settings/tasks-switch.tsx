'use client';

/**
 * The user's tasks settings (docs/tasks.md, "Turning tasks off" and
 * "Require approval"): Use tasks and Require approval, each on or off for
 * the whole app, and for a project either the app's choice or its own.
 * Where tasks are off, chats are told nothing of tasks or grids; where
 * approval is off, agents create the tasks they need without asking.
 * Require merge (docs/tasks.md, "Require merge"), off by default, makes a
 * task with commits done only once they are in the target branch.
 */
import { useEffect, useState } from 'react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';
import { useFieldIds } from '@/hooks/use-field-ids';
import { tasks as tasksApi, type TasksSetting, type TasksSettingName, type TasksSwitchState } from '@/lib/api';
import { failure } from '@/workbench/grids/cell-detail';

const SETTINGS: Array<{ name: TasksSettingName; label: string; id: string; description: string }> = [
  {
    name: 'enabled',
    label: 'Use tasks',
    id: 'use-tasks',
    description: "Tasks, proposals and coverage grids. When disabled, chats don't receive task instructions and the Tasks tab is hidden. Open chats update automatically.",
  },
  {
    name: 'approval',
    label: 'Require approval',
    id: 'require-approval',
    description: 'Agents ask you before they create a task. When disabled, they create and start the tasks they need. Open chats update automatically.',
  },
  {
    name: 'merge',
    label: 'Require merge',
    id: 'require-merge',
    description: 'A task with commits is done only once they are merged into the target branch. Agents merge before done, or after you approve.',
  },
];

const MERGE_OFF: TasksSetting = { install: false, project: null, enabled: false };

const pick = (state: TasksSwitchState | null, name: TasksSettingName): TasksSetting | null => {
  if (!state) return null;
  if (name === 'approval') return state.approval;
  if (name === 'merge') return state.merge ?? MERGE_OFF;
  return state;
};

/** Require merge's target branch: saved when the field loses focus or on Enter. */
function MergeBranch({ state, projectId, save }: {
  state: TasksSwitchState;
  projectId?: string | null;
  save: (branch: string | null) => Promise<void>;
}) {
  const fieldId = useFieldIds();
  const saved = (projectId ? state.mergeBranch?.project : state.mergeBranch?.install) ?? '';
  const [draft, setDraft] = useState(saved);
  useEffect(() => setDraft(saved), [saved]);
  const placeholder = (projectId ? state.mergeBranch?.install : null) ?? 'Default branch';
  const commit = () => {
    const next = draft.trim();
    if (next !== saved) void save(next || null);
  };
  return (
    <SettingRow label="Target branch" description="Empty uses the repository's default branch." htmlFor={fieldId('merge-branch')}>
      <Input
        id={fieldId('merge-branch')}
        aria-label="Target branch"
        className="w-full sm:w-48"
        value={draft}
        placeholder={placeholder}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => { if (event.key === 'Enter') commit(); }}
      />
    </SettingRow>
  );
}

export function TasksSwitch({ projectId }: { projectId?: string | null }) {
  const [state, setState] = useState<TasksSwitchState | null>(null);
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    let gone = false;
    tasksApi.switchState(projectId)
      .then((read) => { if (!gone) setState(read); })
      .catch((e) => { if (!gone) setRefused(failure(e)); });
    return () => { gone = true; };
  }, [projectId]);

  const set = async (name: TasksSettingName, enabled: boolean | null) => {
    setRefused(null);
    try {
      setState(await tasksApi.setSwitch(projectId, enabled, name));
    } catch (e) {
      setRefused(failure(e));
    }
  };

  const saveBranch = async (branch: string | null) => {
    setRefused(null);
    try {
      setState(await tasksApi.setMergeBranch(projectId, branch));
    } catch (e) {
      setRefused(failure(e));
    }
  };

  const merge = pick(state, 'merge');
  const mergeApplies = projectId ? merge?.enabled : merge?.install;

  return (
    <SettingsGroup data-testid="tasks-switch">
      {SETTINGS.map(({ name, label, id, description }) => {
        const setting = pick(state, name);
        if (!projectId) {
          return (
            <SettingRow key={name} label={label} description={description} htmlFor={id}>
              <Switch
                id={id}
                aria-label={label}
                checked={setting?.install ?? name !== 'merge'}
                disabled={!state}
                onCheckedChange={(on) => void set(name, on)}
              />
            </SettingRow>
          );
        }
        const picked = setting ? (setting.project === null ? 'app' : setting.project ? 'on' : 'off') : 'app';
        return (
          <SettingRow key={name} label={label} description={description} htmlFor={id}>
            <Select
              value={picked}
              disabled={!state}
              onValueChange={(value) => void set(name, value === 'app' ? null : value === 'on')}
            >
              <SelectTrigger id={id} aria-label={label} className="w-full sm:w-48">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="app">Same as app ({setting?.install === false ? 'Off' : 'On'})</SelectItem>
                <SelectItem value="on">On</SelectItem>
                <SelectItem value="off">Off</SelectItem>
              </SelectContent>
            </Select>
          </SettingRow>
        );
      })}
      {state && mergeApplies && <MergeBranch state={state} projectId={projectId} save={saveBranch} />}
      {refused && <p className="px-3 pb-3 text-xs text-destructive" role="alert">{refused}</p>}
    </SettingsGroup>
  );
}
