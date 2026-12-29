/**
 * Every setting of a watcher, as fields (docs/designs/watchers-and-topics.md §4):
 * when it runs (events, timer, tool calls, cooldown, report wait), where and
 * when its notes go, how much it reads, its model call timeout, when it
 * pauses, what it remembers, and whether the outcome judge and the Scribe's
 * "why did it fail" questions run. The preset editor in Settings > Watchers
 * and a watcher card's Settings dialog both draw these.
 *
 * A value a preset leaves out takes its kind's default, the same one the
 * server uses, so the fields always show what the watcher runs with.
 */
'use client';

import type { ReactNode } from 'react';

import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { Input } from '@/components/ui/input';
import { RadioGroup, RadioGroupOption } from '@/components/ui/radio-group';
import { Switch } from '@/components/ui/switch';

import { SettingRow, SettingsGroup } from './section';

export type WatcherKind = 'guard' | 'scribe';
export type WatcherEvent = 'turn-end' | 'worker-report' | 'compaction' | 'stopped';
export type NotesTo = 'auto' | 'chat' | 'orchestrator';
export type NotesWhen = 'after-tool-call' | 'turn-end';

export interface WatcherTriggers {
  events?: string[];
  intervalSeconds?: number;
  toolCalls?: number;
  cooldownSeconds?: number;
  reportWaitSeconds?: number;
}

export interface WatcherDelivery {
  notesTo?: NotesTo;
  when?: NotesWhen;
  urgent?: boolean;
}

export type LimitKey =
  | 'readChars'
  | 'toolOutputChars'
  | 'askedChars'
  | 'callTimeoutSeconds'
  | 'pauseAfterFailures'
  | 'memoryFacts'
  | 'memoryThreads';

export type WatcherLimits = Partial<Record<LimitKey, number>>;

/** Every setting a watcher runs with, as the server stores it. */
export interface WatcherSettings {
  triggers: Required<WatcherTriggers>;
  delivery: Required<WatcherDelivery>;
  limits: Required<WatcherLimits>;
  judge: boolean;
  askWhy: boolean;
}

/** A watcher's settings as a preset or a watcher row carries them, any of them left out. */
export interface PartialSettings {
  triggers?: WatcherTriggers;
  delivery?: WatcherDelivery;
  limits?: WatcherLimits;
  judge?: boolean;
  askWhy?: boolean;
}

/** What can start a run, besides the timer and tool calls, in the server's order. */
export const EVENTS: { id: WatcherEvent; label: string; short: string; description: string }[] = [
  { id: 'turn-end', label: 'When a turn ends', short: 'turn end', description: "This chat's own turn" },
  { id: 'worker-report', label: 'When a worker reports', short: 'worker report', description: "A worker's turn ends, before its report reaches this chat" },
  { id: 'compaction', label: 'When a compaction starts', short: 'compaction', description: 'Before the chat forgets its older activity' },
  { id: 'stopped', label: 'When the chat stops', short: 'chat stopped', description: 'The chat is closed for good' },
];

export const LIMITS: { id: LimitKey; label: string; unit: string; description: string; guardOnly?: boolean }[] = [
  { id: 'readChars', label: 'Activity read', unit: 'characters', description: "The most of the chat's new activity one run reads, its latest part" },
  { id: 'toolOutputChars', label: 'Tool output kept', unit: 'characters', description: "The end of each tool's output a run reads, where results print" },
  { id: 'askedChars', label: 'Requests read', unit: 'characters', description: 'How much of what the chat was asked a run reads' },
  { id: 'callTimeoutSeconds', label: 'Model call timeout', unit: 'seconds', description: 'A run whose model call takes longer counts as failed' },
  { id: 'pauseAfterFailures', label: 'Pause after failed runs', unit: 'in a row', description: 'The watcher pauses after this many failed runs in a row' },
  { id: 'memoryFacts', label: 'Facts remembered', unit: 'facts', description: 'How many facts its earlier runs checked a run is told', guardOnly: true },
  { id: 'memoryThreads', label: 'Notes remembered', unit: 'notes', description: 'How many of its own and other guards’ notes a run is told', guardOnly: true },
];

/** The settings a watcher of `kind` runs with when it names none, as the server's kind defaults. */
export function kindDefaults(kind: WatcherKind): WatcherSettings {
  const scribe = kind === 'scribe';
  return {
    triggers: {
      events: scribe ? ['compaction', 'stopped'] : ['turn-end', 'worker-report'],
      intervalSeconds: scribe ? 600 : 300,
      toolCalls: 0,
      cooldownSeconds: 180,
      reportWaitSeconds: 180,
    },
    delivery: { notesTo: 'auto', when: 'after-tool-call', urgent: true },
    limits: {
      readChars: 12000,
      toolOutputChars: 600,
      askedChars: 8000,
      callTimeoutSeconds: 600,
      pauseAfterFailures: 3,
      memoryFacts: 60,
      memoryThreads: 12,
    },
    judge: true,
    askWhy: true,
  };
}

/** `given` with each setting it leaves out taken from `kind`'s defaults. */
export function completeSettings(kind: WatcherKind, given: PartialSettings): WatcherSettings {
  const base = kindDefaults(kind);
  const defined = <T extends object>(value: T | undefined): Partial<T> =>
    Object.fromEntries(Object.entries(value ?? {}).filter(([, v]) => v !== undefined && v !== null)) as Partial<T>;
  return {
    triggers: { ...base.triggers, ...defined(given.triggers) },
    delivery: { ...base.delivery, ...defined(given.delivery) },
    limits: { ...base.limits, ...defined(given.limits) },
    judge: given.judge ?? base.judge,
    askWhy: given.askWhy ?? base.askWhy,
  };
}

/** "5 min", "90 s". */
function duration(seconds: number): string {
  return seconds % 60 === 0 ? `${seconds / 60} min` : `${seconds} s`;
}

/** When a watcher runs, from its own triggers: "Guard · turn end · every 5 min · every 20 tool calls". */
export function runsSummary(kind: WatcherKind, triggers: WatcherTriggers): string {
  const full = completeSettings(kind, { triggers }).triggers;
  const parts: string[] = [kind === 'scribe' ? 'Scribe' : 'Guard'];
  for (const event of EVENTS) if (full.events.includes(event.id)) parts.push(event.short);
  if (full.intervalSeconds > 0) parts.push(`every ${duration(full.intervalSeconds)}`);
  if (full.toolCalls > 0) parts.push(`every ${full.toolCalls} tool calls`);
  return parts.join(' · ');
}

/** The fields' values as typed. */
export interface SettingsDraft {
  events: string[];
  /** Minutes. */
  every: string;
  after: string;
  /** Minutes. */
  cooldown: string;
  /** Seconds. */
  reportWait: string;
  notesTo: NotesTo;
  when: NotesWhen;
  urgent: boolean;
  limits: Record<LimitKey, string>;
  judge: boolean;
  askWhy: boolean;
}

const minutes = (seconds: number) => String(Math.round((seconds / 60) * 100) / 100);

export function settingsDraftOf(kind: WatcherKind, given: PartialSettings): SettingsDraft {
  const full = completeSettings(kind, given);
  return {
    events: EVENTS.map((e) => e.id).filter((id) => full.triggers.events.includes(id)),
    every: minutes(full.triggers.intervalSeconds),
    after: String(full.triggers.toolCalls),
    cooldown: minutes(full.triggers.cooldownSeconds),
    reportWait: String(full.triggers.reportWaitSeconds),
    notesTo: full.delivery.notesTo,
    when: full.delivery.when,
    urgent: full.delivery.urgent,
    limits: Object.fromEntries(LIMITS.map((l) => [l.id, String(full.limits[l.id])])) as Record<LimitKey, string>,
    judge: full.judge,
    askWhy: full.askWhy,
  };
}

/** A number of 0 or more from a field; empty is 0, anything else null. */
function amount(text: string): number | null {
  if (text.trim() === '') return 0;
  const value = Number(text);
  return Number.isFinite(value) && value >= 0 ? value : null;
}

/** The settings the fields say, or what is wrong with them. */
export function settingsOfDraft(draft: SettingsDraft): { settings: WatcherSettings } | { error: string } {
  const every = amount(draft.every);
  const after = amount(draft.after);
  const cooldown = amount(draft.cooldown);
  const reportWait = amount(draft.reportWait);
  if (every === null) return { error: 'Enter the timer as a number of minutes, or 0 for none' };
  if (after === null || !Number.isInteger(after)) return { error: 'Enter the tool calls as a whole number, or 0 for none' };
  if (cooldown === null) return { error: 'Enter the cooldown as a number of minutes' };
  if (reportWait === null || !Number.isInteger(reportWait)) return { error: 'Enter the report wait as a whole number of seconds' };
  const events = EVENTS.map((e) => e.id).filter((id) => draft.events.includes(id));
  const intervalSeconds = Math.round(every * 60);
  if (events.length === 0 && intervalSeconds === 0 && after === 0) {
    return { error: 'Choose at least one event, a timer or a tool-call count' };
  }
  const limits = {} as Required<WatcherLimits>;
  for (const limit of LIMITS) {
    const value = Number(draft.limits[limit.id]);
    if (!Number.isInteger(value) || value < 1) return { error: `Enter ${limit.label} as a whole number of 1 or more` };
    limits[limit.id] = value;
  }
  return {
    settings: {
      triggers: { events, intervalSeconds, toolCalls: after, cooldownSeconds: Math.round(cooldown * 60), reportWaitSeconds: reportWait },
      delivery: { notesTo: draft.notesTo, when: draft.when, urgent: draft.urgent },
      limits,
      judge: draft.judge,
      askWhy: draft.askWhy,
    },
  };
}

function NumberField({ id, value, unit, onChange, step }: { id: string; value: string; unit: string; onChange: (value: string) => void; step?: string }) {
  return (
    <div className="flex items-center gap-2">
      <Input id={id} type="number" min={0} step={step} inputMode="numeric" value={value} onChange={(e) => onChange(e.target.value)} containerClassName="w-24" />
      <span className="text-sm text-t-muted">{unit}</span>
    </div>
  );
}

/**
 * The settings groups. `idPrefix` keeps ids apart when two forms are on one
 * page; `before` goes first in When it runs.
 */
export function WatcherSettingsFields({ kind, draft, onChange, idPrefix, before }: {
  kind: WatcherKind;
  draft: SettingsDraft;
  onChange: (change: Partial<SettingsDraft>) => void;
  idPrefix: string;
  /** Rows shown first in When it runs. */
  before?: ReactNode;
}) {
  const guard = kind === 'guard';
  const id = (name: string) => `${idPrefix}-${name}`;
  return (
    <>
      <SettingsGroup title="When it runs" description="It runs only when the chat has new activity since its last run.">
        {before}
        {EVENTS.map((event) => (
          <SettingRow key={event.id} label={event.label} description={event.description} htmlFor={id(`event-${event.id}`)}>
            <Checkbox
              id={id(`event-${event.id}`)}
              checked={draft.events.includes(event.id)}
              onCheckedChange={(on) => onChange({
                events: EVENTS.map((e) => e.id).filter((e) => (e === event.id ? on === true : draft.events.includes(e))),
              })}
            />
          </SettingRow>
        ))}
        <SettingRow label="Every" description="Also runs on a timer while the chat works. 0 for no timer." htmlFor={id('every')}>
          <NumberField id={id('every')} value={draft.every} unit="minutes" step="any" onChange={(every) => onChange({ every })} />
        </SettingRow>
        <SettingRow label="After" description="Also runs after this many tool calls, to catch a problem mid-turn. 0 for none." htmlFor={id('after')}>
          <NumberField id={id('after')} value={draft.after} unit="tool calls" onChange={(after) => onChange({ after })} />
        </SettingRow>
        <SettingRow label="Cooldown" description="The shortest time between two runs on one chat. Anything that happens meanwhile is read in the next run." htmlFor={id('cooldown')}>
          <NumberField id={id('cooldown')} value={draft.cooldown} unit="minutes" step="any" onChange={(cooldown) => onChange({ cooldown })} />
        </SettingRow>
        {guard && (
          <SettingRow label="Report wait" description="How long a worker's report waits for this guard's notes before it goes without them." htmlFor={id('report-wait')}>
            <NumberField id={id('report-wait')} value={draft.reportWait} unit="seconds" onChange={(reportWait) => onChange({ reportWait })} />
          </SettingRow>
        )}
      </SettingsGroup>

      <SettingsGroup title="Notes" description={guard ? 'Where its notes and questions go, and when they arrive.' : 'When its questions arrive.'}>
        {guard && (
          <SettingRow label="Notes go to" stack>
            <RadioGroup aria-label="Notes go to" value={draft.notesTo} onValueChange={(notesTo) => onChange({ notesTo: notesTo as NotesTo })}>
              <RadioGroupOption value="auto" aria-label="Automatic" means="A worker's notes go to its orchestrator; urgent stops reach the worker too">Automatic</RadioGroupOption>
              <RadioGroupOption value="chat" aria-label="The chat itself" means="Every note goes to the chat it is about, worker or not">The chat itself</RadioGroupOption>
              <RadioGroupOption value="orchestrator" aria-label="Its orchestrator" means="A worker's notes and urgent stops go only to its orchestrator">Its orchestrator</RadioGroupOption>
            </RadioGroup>
          </SettingRow>
        )}
        <SettingRow label="Notes arrive" stack>
          <RadioGroup aria-label="Notes arrive" value={draft.when} onValueChange={(when) => onChange({ when: when as NotesWhen })}>
            <RadioGroupOption value="after-tool-call" aria-label="After its current tool call" means="A busy chat reads them before its next step">After its current tool call</RadioGroupOption>
            <RadioGroupOption value="turn-end" aria-label="When its turn ends" means="Queued until the chat's turn ends">When its turn ends</RadioGroupOption>
          </RadioGroup>
        </SettingRow>
        {guard && (
          <SettingRow label="Urgent stops" description="An urgent concern interrupts the turn at once. Off, it arrives as a note." htmlFor={id('urgent')}>
            <Switch id={id('urgent')} checked={draft.urgent} onCheckedChange={(urgent) => onChange({ urgent })} />
          </SettingRow>
        )}
        {guard && (
          <SettingRow label="Outcome judge" description="After a turn that answers its notes, one model call reads whether the chat acted on them." htmlFor={id('judge')}>
            <Switch id={id('judge')} checked={draft.judge} onCheckedChange={(judge) => onChange({ judge })} />
          </SettingRow>
        )}
        {!guard && (
          <SettingRow label="Ask why attempts failed" description="Asks a chat why an attempt it dropped failed, once the attempt is over." htmlFor={id('ask-why')}>
            <Switch id={id('ask-why')} checked={draft.askWhy} onCheckedChange={(askWhy) => onChange({ askWhy })} />
          </SettingRow>
        )}
      </SettingsGroup>

      <Collapsible className="mb-8">
        <CollapsibleTriggerRow>Advanced</CollapsibleTriggerRow>
        <CollapsibleContent className="pt-3">
          <SettingsGroup title="Limits" description="How much one run reads and remembers, and when the watcher gives up." className="mb-0">
            {LIMITS.filter((limit) => guard || !limit.guardOnly).map((limit) => (
              <SettingRow key={limit.id} label={limit.label} description={limit.description} htmlFor={id(`limit-${limit.id}`)}>
                <NumberField
                  id={id(`limit-${limit.id}`)}
                  value={draft.limits[limit.id]}
                  unit={limit.unit}
                  onChange={(value) => onChange({ limits: { ...draft.limits, [limit.id]: value } })}
                />
              </SettingRow>
            ))}
          </SettingsGroup>
        </CollapsibleContent>
      </Collapsible>
    </>
  );
}
