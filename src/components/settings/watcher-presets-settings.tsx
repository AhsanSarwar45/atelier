/**
 * Settings > Watchers: the watcher presets chats are offered, listed, and one
 * of them open in the editor (`item=<id>`, or `new` for a draft).
 *
 * Mounted in a project's settings it saves presets for that project; in the
 * app's settings, for every project. A built-in, or a preset saved for every
 * project, edited here is saved as this screen's own copy, which replaces it
 * until Reset brings it back. A watcher keeps the copy it was added with, so
 * a change reaches only watchers added afterwards.
 */
'use client';

import { useCallback, useEffect, useMemo, useState } from 'react';
import { ArrowLeft, Copy, Plus, RotateCcw, Save, Trash2 } from 'lucide-react';

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { Textarea } from '@/components/ui/textarea';
import { request } from '@/lib/api';

import { useOpenItem } from './item-page';
import { DetailHeader, Label, ListEmpty, ListGroup, ListHeader, ListRow, MoreMenu, StateDot, type Tone } from './library-list';
import { SettingRow, SettingsGroup } from './section';
import { slugOf } from './workflows-settings';

type Place = 'project' | 'install';

export interface WatcherPreset {
  id: string;
  name: string;
  prompt: string;
  scope: 'tree' | 'chat';
  triggers: { events: string[]; intervalSeconds: number; toolCalls: number; cooldownSeconds?: number };
  /** The kinds of reply the watcher sends back; absent means every kind. */
  returns?: string[];
  builtIn: boolean;
  savedIn: Place | null;
  /** What deleting this saved preset brings back, if anything. */
  replaces: WatcherPreset | null;
}

export const NEW_PRESET = 'new';

export const EVENTS: { id: string; label: string; short: string; description: string }[] = [
  { id: 'turn-end', label: 'When a turn ends', short: 'turn end', description: 'After each reply the chat finishes' },
  { id: 'compaction', label: 'When the chat compacts', short: 'compaction', description: 'Before older messages are summarised' },
  { id: 'worker-report', label: 'When a worker reports', short: 'worker report', description: 'When a worker this chat started finishes a turn' },
];

/** What a watcher can send back, in the order the server lists them. */
export const KINDS: { id: string; label: string; description: string }[] = [
  { id: 'entries', label: 'Ledger entries', description: 'Records what the chat tried, measured and decided' },
  { id: 'warnings', label: 'Repeat warnings', description: 'Stops the chat when it repeats settled work' },
  { id: 'drift', label: 'Drift warnings', description: 'Stops the chat when its work goes against what it was asked' },
  { id: 'concerns', label: 'Concerns', description: 'Review notes, sent when the turn ends unless urgent' },
  { id: 'asks', label: 'Questions', description: 'Asks the chat for a missing explanation or measurement' },
];

/** The cooldown, in seconds, of a preset that does not say. */
const COOLDOWN_SECONDS = 180;

/** "Turn end · every 10 min · after 30 tool calls". */
export function triggerSummary(triggers: WatcherPreset['triggers']): string {
  const parts = EVENTS.filter((e) => triggers.events.includes(e.id)).map((e) => e.short);
  if (triggers.intervalSeconds > 0) parts.push(`every ${Math.round(triggers.intervalSeconds / 60)} min`);
  if (triggers.toolCalls > 0) parts.push(`after ${triggers.toolCalls} tool calls`);
  if (parts.length === 0) return 'Only when run by hand';
  const text = parts.join(' · ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** Where a preset comes from, as this screen sees it, and the dot it wears. */
export function sourceOf(preset: WatcherPreset, here: Place): { label: string; tone: Tone } {
  if (preset.savedIn === null) return { label: 'Built in', tone: 'quiet' };
  if (preset.savedIn !== here) return { label: 'All projects', tone: 'quiet' };
  if (preset.replaces) return { label: 'Edited', tone: 'warn' };
  return { label: 'Custom', tone: 'good' };
}

async function ask<T>(body: Record<string, unknown>): Promise<T> {
  const response = await request('/api/workbench/watchers', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  const answer = (await response.json().catch(() => ({}))) as T & { error?: string };
  if (!response.ok) throw new Error(answer.error ?? `The app answered ${response.status}`);
  return answer;
}

export function WatcherPresetsSettings({ projectId, item, onItem }: {
  /** The project whose presets these are; without one, every project's. */
  projectId?: string;
  item?: string | null;
  onItem?: (item: string | null) => void;
}) {
  const here: Place = projectId ? 'project' : 'install';
  const [open, setOpen] = useOpenItem(item, onItem);
  const [presets, setPresets] = useState<WatcherPreset[]>();
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  // Duplicate opens a draft filled from the preset it copies.
  const [copyOf, setCopyOf] = useState<WatcherPreset | null>(null);
  const [justSaved, setJustSaved] = useState<string | null>(null);
  const where = useMemo<Record<string, string>>(() => (projectId ? { projectId } : ({} as Record<string, string>)), [projectId]);

  const load = useCallback(async () => {
    setError('');
    try {
      const answer = await ask<{ presets: WatcherPreset[] }>({ action: 'presets', ...where });
      setPresets(answer.presets ?? []);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [where]);
  useEffect(() => {
    void load();
  }, [load]);

  const shown = useMemo(() => {
    const words = query.trim().toLowerCase();
    return (presets ?? []).filter((p) => !words || p.name.toLowerCase().includes(words));
  }, [presets, query]);

  let body;
  if (error && !presets) {
    body = <ReadFailed what="Couldn't load watcher presets" why={error} onRetry={() => void load()} />;
  } else if (!presets) {
    body = <div className="flex justify-center py-12"><Spinner /></div>;
  } else if (open && (open === NEW_PRESET || presets.some((p) => p.id === open))) {
    body = (
      <PresetEditor
        key={`${open}-${copyOf?.id ?? ''}`}
        preset={open === NEW_PRESET ? null : presets.find((p) => p.id === open)!}
        copyOf={open === NEW_PRESET ? copyOf : null}
        presets={presets}
        here={here}
        where={where}
        justSaved={justSaved === open}
        onChanged={async (id) => {
          await load();
          setJustSaved(id);
          setCopyOf(null);
          if (id && id !== open) setOpen(id);
        }}
        onDuplicate={(preset) => { setCopyOf(preset); setOpen(NEW_PRESET); }}
        onBack={() => { setCopyOf(null); setOpen(null); }}
      />
    );
  } else {
    body = (
      <>
        <ListHeader query={query} onQuery={setQuery} placeholder="Search presets">
          <Button size="sm" onClick={() => { setCopyOf(null); setOpen(NEW_PRESET); }}>
            <Plus className="size-3.5" />
            <Label>New preset</Label>
          </Button>
        </ListHeader>
        {shown.length === 0 ? (
          <ListEmpty>No results</ListEmpty>
        ) : (
          <ListGroup>
            {shown.map((preset) => {
              const source = sourceOf(preset, here);
              return (
                <ListRow
                  key={preset.id}
                  testId={`watcher-preset-row-${preset.id}`}
                  title={preset.name}
                  subtitle={triggerSummary(preset.triggers)}
                  tone={source.tone}
                  stateLabel={source.label}
                  showState
                  selected={false}
                  onSelect={() => setOpen(preset.id)}
                />
              );
            })}
          </ListGroup>
        )}
      </>
    );
  }

  return <div data-testid="watcher-presets-settings" className="mx-auto w-full min-w-0 max-w-3xl">{body}</div>;
}

interface Draft {
  name: string;
  prompt: string;
  events: string[];
  minutes: string;
  toolCalls: string;
  cooldown: string;
  returns: string[];
  tree: boolean;
}

function draftOf(preset: WatcherPreset | null): Draft {
  const all = KINDS.map((k) => k.id);
  if (!preset) return { name: '', prompt: '', events: ['turn-end'], minutes: '', toolCalls: '', cooldown: String(COOLDOWN_SECONDS / 60), returns: all, tree: true };
  const { intervalSeconds, toolCalls, events } = preset.triggers;
  const cooldownSeconds = preset.triggers.cooldownSeconds ?? COOLDOWN_SECONDS;
  return {
    name: preset.name,
    prompt: preset.prompt,
    events: [...events],
    minutes: intervalSeconds > 0 ? String(Math.round(intervalSeconds / 60)) : '',
    toolCalls: toolCalls > 0 ? String(toolCalls) : '',
    cooldown: cooldownSeconds > 0 ? String(Math.round(cooldownSeconds / 60)) : '',
    returns: preset.returns ? all.filter((k) => preset.returns?.includes(k)) : all,
    tree: preset.scope !== 'chat',
  };
}

/** A whole number of 0 or more from a field; empty is 0, anything else null. */
function whole(text: string): number | null {
  if (text.trim() === '') return 0;
  const value = Number(text);
  return Number.isInteger(value) && value >= 0 ? value : null;
}

function PresetEditor({ preset, copyOf, presets, here, where, justSaved, onChanged, onDuplicate, onBack }: {
  preset: WatcherPreset | null;
  copyOf: WatcherPreset | null;
  presets: WatcherPreset[];
  here: Place;
  where: Record<string, string>;
  justSaved: boolean;
  onChanged: (id: string | null) => Promise<void>;
  onDuplicate: (preset: WatcherPreset) => void;
  onBack: () => void;
}) {
  const start = useMemo(() => {
    if (!copyOf) return draftOf(preset);
    return { ...draftOf(copyOf), name: `${copyOf.name} copy` };
  }, [preset, copyOf]);
  const [draft, setDraft] = useState<Draft>(start);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState(justSaved ? 'Saved' : '');
  const [asking, setAsking] = useState<'delete' | 'reset' | null>(null);
  const dirty = JSON.stringify(draft) !== JSON.stringify(draftOf(preset)) || (!preset && !!copyOf);
  const edit = (change: Partial<Draft>) => {
    setNotice('');
    setDraft((d) => ({ ...d, ...change }));
  };

  // Only a copy saved on this screen is reset or deleted here.
  const own = preset?.savedIn === here;
  const resets = own && preset?.replaces;
  const source = preset ? sourceOf(preset, here) : null;
  const shownTriggers = {
    events: draft.events,
    intervalSeconds: (whole(draft.minutes) ?? 0) * 60,
    toolCalls: whole(draft.toolCalls) ?? 0,
  };

  async function save() {
    const minutes = whole(draft.minutes);
    const toolCalls = whole(draft.toolCalls);
    const cooldown = whole(draft.cooldown);
    if (!draft.name.trim()) return setError('Name is required');
    if (!draft.prompt.trim()) return setError('Prompt is required');
    if (minutes === null) return setError('Enter the minutes as a whole number');
    if (toolCalls === null) return setError('Enter the tool calls as a whole number');
    if (cooldown === null) return setError('Enter the cooldown as a whole number of minutes');
    if (draft.returns.length === 0) return setError('Choose at least one thing the watcher sends back');
    const id = preset?.id ?? slugOf(draft.name, presets.map((p) => p.id), 'watcher').slice(0, 40);
    setSaving(true);
    setError('');
    try {
      await ask({
        action: 'preset.save',
        ...where,
        scope: here,
        preset: {
          id,
          name: draft.name.trim(),
          prompt: draft.prompt.trim(),
          scope: draft.tree ? 'tree' : 'chat',
          output: 'notice',
          returns: draft.returns,
          triggers: { events: draft.events, intervalSeconds: minutes * 60, toolCalls, cooldownSeconds: cooldown * 60 },
        },
      });
      setNotice('Saved');
      await onChanged(id);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  async function remove() {
    if (!preset) return;
    setSaving(true);
    try {
      await ask({ action: 'preset.delete', ...where, scope: here, id: preset.id });
      if (preset.replaces) {
        await onChanged(preset.id);
        setDraft(draftOf(preset.replaces));
        setNotice('Reset');
      } else {
        await onChanged(null);
        onBack();
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  const resetWord = preset?.replaces?.builtIn ? 'Reset to default' : 'Reset to the app version';

  return (
    <div className="min-w-0">
      <Button variant="ghost" size="sm" className="-ml-2 mb-2" onClick={onBack} data-testid="back-to-list">
        <ArrowLeft className="size-4" />
        Watchers
      </Button>
      <DetailHeader
        title={draft.name.trim() || 'New preset'}
        meta={
          <>
            {source && <span className="inline-flex items-center gap-1.5"><StateDot tone={source.tone} />{source.label}</span>}
            <span>{triggerSummary(shownTriggers)}</span>
          </>
        }
        actions={
          <>
            {notice && !dirty && <span role="status" className="text-xs text-t-muted">{notice}</span>}
            <Button size="sm" disabled={saving || (!dirty && !error)} onClick={() => void save()}>
              <Save className="size-3.5" />
              Save
            </Button>
            {preset && (
              <MoreMenu disabled={saving}>
                <DropdownMenuItem onSelect={() => onDuplicate(preset)}>
                  <Copy />
                  Duplicate
                </DropdownMenuItem>
                {resets && (
                  <DropdownMenuItem onSelect={() => setAsking('reset')}>
                    <RotateCcw />
                    {resetWord}
                  </DropdownMenuItem>
                )}
                {own && !resets && (
                  <DropdownMenuItem variant="destructive" onSelect={() => setAsking('delete')}>
                    <Trash2 />
                    Delete
                  </DropdownMenuItem>
                )}
              </MoreMenu>
            )}
          </>
        }
      />
      {error && <Panel tone="danger" role="alert" className="mt-4 text-sm text-danger">{error}</Panel>}

      <SettingsGroup title="General" className="mt-6">
        <SettingRow label="Name" htmlFor="watcher-preset-name">
          <Input id="watcher-preset-name" value={draft.name} placeholder="API guard" onChange={(e) => edit({ name: e.target.value })} className="w-full sm:w-72" />
        </SettingRow>
        <SettingRow label="Watch workers" description="Also read the workers this chat starts" htmlFor="watcher-preset-tree">
          <Switch id="watcher-preset-tree" checked={draft.tree} onCheckedChange={(tree) => edit({ tree })} />
        </SettingRow>
      </SettingsGroup>

      <section className="mb-8">
        <h2 className="text-base font-semibold text-t-primary">
          <label htmlFor="watcher-preset-prompt">Prompt</label>
        </h2>
        <p className="mb-3 mt-0.5 text-sm text-t-tertiary">What the watcher looks for in the chat&apos;s new activity, and when it warns.</p>
        <Textarea
          id="watcher-preset-prompt"
          value={draft.prompt}
          placeholder="Warn when the chat changes the public API."
          onChange={(e) => edit({ prompt: e.target.value })}
          className="min-h-[18rem] font-mono text-sm leading-relaxed"
        />
      </section>

      <SettingsGroup title="Runs" description="The watcher runs only when the chat did something since its last run.">
        {EVENTS.map((event) => (
          <SettingRow key={event.id} label={event.label} description={event.description} htmlFor={`watcher-preset-${event.id}`}>
            <Switch
              id={`watcher-preset-${event.id}`}
              checked={draft.events.includes(event.id)}
              onCheckedChange={(on) => edit({
                events: on ? EVENTS.map((e) => e.id).filter((e) => e === event.id || draft.events.includes(e)) : draft.events.filter((e) => e !== event.id),
              })}
            />
          </SettingRow>
        ))}
        <SettingRow label="Every" description="Leave empty to turn off" htmlFor="watcher-preset-minutes">
          <div className="flex items-center gap-2">
            <Input id="watcher-preset-minutes" type="number" min={1} inputMode="numeric" value={draft.minutes} placeholder="Off" onChange={(e) => edit({ minutes: e.target.value })} className="w-24" />
            <span className="text-sm text-t-muted">minutes</span>
          </div>
        </SettingRow>
        <SettingRow label="After" description="Leave empty to turn off" htmlFor="watcher-preset-tool-calls">
          <div className="flex items-center gap-2">
            <Input id="watcher-preset-tool-calls" type="number" min={1} inputMode="numeric" value={draft.toolCalls} placeholder="Off" onChange={(e) => edit({ toolCalls: e.target.value })} className="w-24" />
            <span className="text-sm text-t-muted">tool calls</span>
          </div>
        </SettingRow>
        <SettingRow label="Cooldown" description="The shortest time between two runs on one chat. Anything that happens meanwhile is read in the next run." htmlFor="watcher-preset-cooldown">
          <div className="flex items-center gap-2">
            <Input id="watcher-preset-cooldown" type="number" min={0} inputMode="numeric" value={draft.cooldown} placeholder="None" onChange={(e) => edit({ cooldown: e.target.value })} className="w-24" />
            <span className="text-sm text-t-muted">minutes</span>
          </div>
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="Sends back" description="Anything else in the watcher's reply is ignored.">
        {KINDS.map((kind) => (
          <SettingRow key={kind.id} label={kind.label} description={kind.description} htmlFor={`watcher-preset-returns-${kind.id}`}>
            <Switch
              id={`watcher-preset-returns-${kind.id}`}
              checked={draft.returns.includes(kind.id)}
              onCheckedChange={(on) => edit({
                returns: KINDS.map((k) => k.id).filter((k) => (k === kind.id ? on : draft.returns.includes(k))),
              })}
            />
          </SettingRow>
        ))}
      </SettingsGroup>

      <p className="text-xs text-t-muted">
        {here === 'project' ? 'Saved for this project.' : 'Saved for every project.'} Watchers already added keep the version they were added with.
      </p>

      <AlertDialog open={asking !== null} onOpenChange={(next) => !next && setAsking(null)}>
        <AlertDialogContent>
          <AlertDialogTitle>{asking === 'reset' ? `${resetWord}?` : 'Delete this preset?'}</AlertDialogTitle>
          <AlertDialogDescription>
            {asking === 'reset'
              ? `Your changes to ${preset?.name ?? 'this preset'} will be lost.`
              : `${preset?.name ?? 'This preset'} will no longer be offered when adding a watcher.`}
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => void remove()}>{asking === 'reset' ? 'Reset' : 'Delete'}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
