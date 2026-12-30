/**
 * A provider's settings, drawn from its adapter's schema: one row per key, the
 * control that edits it, and a word on where the value in force comes from when
 * that is not the file being edited.
 *
 * Every change is written at once, to one file — the account's own, or the
 * project's shared or local file — and the screen redraws from what the server
 * read back, so what is shown is always what is on disk (bw-2t1c.4, .5).
 */
'use client';

import { createElement, useCallback, useEffect, useMemo, useState, type MouseEvent } from 'react';

import { providerDefault } from '@/components/settings/agent-picker';
import type { Control, DefaultKind, ProviderPageDef, ProviderSchema, SettingDef } from '@/components/settings/provider-schema';
import {
  effective,
  getPath,
  readDefaults,
  readSettings,
  writeDefault,
  writeSettings,
  type Layer,
  type Scope,
  type SettingsView,
} from '@/components/settings/provider-settings-api';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { providerSettingIcon } from '@/components/settings/setting-icons';
import { useProviderModels } from '@/components/settings/use-provider-models';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { savedModel, type ProviderDefaultsReply } from '@/workbench/model-rows';
import type { Provider } from '@/workbench/protocol';

const UNSET = '__unset__';
/** A choice whose value in the file is an empty string, which a select cannot hold. */
const EMPTY = '__empty__';

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A control's own idea of the value, as text the user can edit. */
function asText(value: unknown): string {
  if (value === undefined || value === null) return '';
  if (typeof value === 'string') return value;
  if (typeof value === 'number' || typeof value === 'boolean') return String(value);
  return JSON.stringify(value);
}

/** A value as its control names it. */
function valueName(control: Control, value: unknown): string {
  if (typeof value === 'boolean') return value ? 'On' : 'Off';
  const listed = control.kind === 'choice' ? control.choices.find((c) => c.value === value) : undefined;
  return listed?.label ?? asText(value);
}

function linesOf(value: unknown): string {
  return Array.isArray(value) ? value.map(asText).join('\n') : '';
}

function pairsOf(value: unknown): string {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return '';
  return Object.entries(value as Record<string, unknown>)
    .map(([k, v]) => `${k}=${asText(v)}`)
    .join('\n');
}

function ChoiceControl({
  control,
  value,
  onChange,
  id,
  scope,
  provider,
  model,
  unset,
}: {
  control: Extract<Control, { kind: 'choice' }>;
  value: unknown;
  onChange: (v: unknown) => void;
  id: string;
  scope: Scope;
  provider: Provider;
  /** The model whose efforts are offered. */
  model?: string;
  /** What the row says when this file has no value. */
  unset: string;
}) {
  const text = asText(value);
  const listed = control.plus !== undefined;
  const offered = useProviderModels(listed ? provider : null, scope.profileId, scope.kind === 'project' ? scope.projectPath : undefined, model);
  const own =
    control.plus === 'models'
      ? offered.models.filter((c) => c.value !== 'default')
      : control.plus === 'efforts'
        ? offered.efforts
        : [];
  // A value the provider ignores from this kind of file is not offered here,
  // so the user is never handed a choice that does nothing (bw-6ecp.10).
  const honoured = control.choices.filter((c) => !c.scopes || c.scopes.includes(scope.kind));
  const choices = [...honoured, ...own.filter((c) => !control.choices.some((mine) => mine.value === c.value))];
  // A value the CLI does not list now is still shown as set, never as unset.
  if (text && listed && !choices.some((c) => c.value === text) && !(control.free && text)) choices.push({ value: text, label: text });
  const known = choices.some((c) => c.value === text);
  const picked = value === '' && known ? EMPTY : text === '' ? UNSET : text;
  const [custom, setCustom] = useState(false);
  const [draft, setDraft] = useState(text);
  const [replacing, setReplacing] = useState(false);
  useEffect(() => setDraft(text), [text]);
  // The key's other shape. Drawing the select over it would read the table as
  // unset and then write a string in its place, losing what the file said
  // (bw-6ecp.13). So it is shown as it stands, and replacing it is a click.
  const table = control.table && value !== null && typeof value === 'object' ? value : null;
  if (table && !replacing) {
    return (
      <div className="flex items-center gap-2">
        <Tooltip label={JSON.stringify(table)}>
          <Badge variant="secondary" size="sm" data-testid={`${id}-table`}>
            {control.table} — set in the file
          </Badge>
        </Tooltip>
        <Button variant="outline" size="sm" onClick={() => setReplacing(true)} data-testid={`${id}-replace`}>
          Replace…
        </Button>
      </div>
    );
  }
  if (control.free && (custom || (text && !known))) {
    return (
      <div className="flex items-center gap-2">
        <Input
          id={id}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => {
            if (draft.trim() === '') {
              onChange(null);
              setCustom(false);
            } else if (draft !== text) onChange(draft.trim());
          }}
          onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
          className="w-56 font-mono text-xs"
          placeholder="Custom value"
        />
      </div>
    );
  }
  return (
    <Select
      value={picked}
      onValueChange={(v) => {
        if (v === UNSET) onChange(null);
        else if (v === EMPTY) onChange('');
        else if (v === '__other__') setCustom(true);
        else onChange(v);
      }}
    >
      <SelectTrigger id={id} className="w-56">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={UNSET}>{unset}</SelectItem>
        {choices.map((c) => (
          <SelectItem key={c.value} value={c.value === '' ? EMPTY : c.value}>
            {c.label}
            {c.hint && <span className="ml-2 text-xs text-t-muted">{c.hint}</span>}
          </SelectItem>
        ))}
        {control.free && <SelectItem value="__other__">Custom…</SelectItem>}
      </SelectContent>
    </Select>
  );
}

function ToggleControl({ value, onChange, id, unset }: { value: unknown; onChange: (v: unknown) => void; id: string; unset: string }) {
  const text = value === true ? 'true' : value === false ? 'false' : UNSET;
  return (
    <Select value={text} onValueChange={(v) => onChange(v === UNSET ? null : v === 'true')}>
      <SelectTrigger id={id} className="w-56">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={UNSET}>{unset}</SelectItem>
        <SelectItem value="true">On</SelectItem>
        <SelectItem value="false">Off</SelectItem>
      </SelectContent>
    </Select>
  );
}

function TextControl({
  control,
  value,
  onChange,
  id,
}: {
  control: Extract<Control, { kind: 'text' | 'number' }>;
  value: unknown;
  onChange: (v: unknown) => void;
  id: string;
}) {
  const text = asText(value);
  const [draft, setDraft] = useState(text);
  useEffect(() => setDraft(text), [text]);
  const commit = () => {
    const trimmed = draft.trim();
    if (trimmed === text) return;
    if (trimmed === '') onChange(null);
    else if (control.kind === 'number') {
      const n = Number(trimmed);
      if (Number.isFinite(n)) onChange(n);
      else setDraft(text);
    } else onChange(draft);
  };
  return (
    <Input
      id={id}
      type={control.kind === 'number' ? 'number' : 'text'}
      min={control.kind === 'number' ? control.min : undefined}
      max={control.kind === 'number' ? control.max : undefined}
      step={control.kind === 'number' ? control.step : undefined}
      value={draft}
      placeholder={control.kind === 'text' ? control.placeholder : undefined}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
      containerClassName="w-56"
      className={cn('w-56', (control.kind === 'number' || (control.kind === 'text' && control.mono)) && 'font-mono text-xs')}
    />
  );
}

function LinesControl({
  value,
  onChange,
  id,
  placeholder,
  pairs,
}: {
  value: unknown;
  onChange: (v: unknown) => void;
  id: string;
  placeholder?: string;
  /** `KEY=value` rows making an object, rather than one string per line. */
  pairs?: boolean;
}) {
  const text = pairs ? pairsOf(value) : linesOf(value);
  const [draft, setDraft] = useState(text);
  const [wrong, setWrong] = useState<string | null>(null);
  useEffect(() => setDraft(text), [text]);
  const commit = () => {
    if (draft.trim() === text.trim()) return;
    const rows = draft
      .split('\n')
      .map((l) => l.trim())
      .filter(Boolean);
    if (rows.length === 0) return onChange(null);
    if (!pairs) return onChange(rows);
    const map: Record<string, string> = {};
    const bad: string[] = [];
    for (const row of rows) {
      const at = row.indexOf('=');
      if (at <= 0) bad.push(row);
      else map[row.slice(0, at).trim()] = row.slice(at + 1);
    }
    // A typo used to be swallowed: the line was dropped without a word, and a
    // box of nothing but typos wrote `{}` over every variable already there
    // (bw-6ecp.11). Nothing is written until every line is a pair.
    if (bad.length > 0) {
      setWrong(`Invalid format. Use NAME=value: ${bad.join(', ')}`);
      return;
    }
    setWrong(null);
    onChange(map);
  };
  return (
    <div className="w-full space-y-1">
      <Textarea
        id={id}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        placeholder={pairs ? 'NAME=value' : placeholder}
        rows={Math.min(8, Math.max(2, draft.split('\n').length))}
        className="w-full font-mono text-xs"
        spellCheck={false}
      />
      {wrong && (
        <p className="text-xs text-danger" role="alert" data-testid={`${id}-wrong`}>
          {wrong}
        </p>
      )}
    </div>
  );
}

function SettingControl({
  def,
  value,
  onChange,
  id,
  scope,
  provider,
  defaults,
  unset,
}: {
  def: SettingDef;
  value: unknown;
  onChange: (v: unknown) => void;
  id: string;
  scope: Scope;
  provider: Provider;
  defaults: ProviderDefaultsReply | null;
  unset: string;
}) {
  switch (def.control.kind) {
    case 'choice':
      return (
        <ChoiceControl
          control={def.control}
          value={value}
          onChange={onChange}
          id={id}
          scope={scope}
          provider={provider}
          model={def.default === 'effort' ? defaults?.defaultModel?.value : undefined}
          unset={unset}
        />
      );
    case 'toggle':
      return <ToggleControl value={value} onChange={onChange} id={id} unset={unset} />;
    case 'text':
    case 'number':
      return <TextControl control={def.control} value={value} onChange={onChange} id={id} />;
    case 'list':
      return <LinesControl value={value} onChange={onChange} id={id} placeholder={def.control.placeholder} />;
    case 'map':
      return <LinesControl value={value} onChange={onChange} id={id} pairs />;
  }
}

/** A page's own note, and the section of this app it leads to: this project's, on a project's screen. */
function PageNote({ note, scope }: { note: NonNullable<ProviderPageDef['note']>; scope: Scope }) {
  const link = note.link;
  const open = (event: MouseEvent) => {
    if (!link || scope.kind !== 'project') return;
    event.preventDefault();
    const destination = new URL(window.location.href);
    destination.searchParams.set('settings', link.section);
    if (link.tab) destination.searchParams.set('ptab', link.tab);
    else destination.searchParams.delete('ptab');
    window.location.assign(destination);
  };
  return (
    <p className="mb-4 text-sm text-t-secondary" data-testid="settings-page-note">
      {note.text}{' '}
      {link && (
        <Button mode="link" underlined="solid" size="inherit" asChild>
          <a href={`/settings?${new URLSearchParams({ section: link.section, ...(link.tab && { tab: link.tab }) })}`} onClick={open}>
            {link.label}
          </a>
        </Button>
      )}
    </p>
  );
}

const SAVED: Record<DefaultKind, (defaults: ProviderDefaultsReply) => string | null> = {
  model: savedModel,
  effort: (defaults) => defaults.effort,
  permission: (defaults) => defaults.permissionMode,
};

export function ProviderSettingsPanel({
  provider,
  schema,
  scope,
  page,
  layer,
}: {
  provider: Provider;
  schema: ProviderSchema;
  scope: Scope;
  /** Which of the schema's pages to draw. */
  page: string;
  /** The file a change is written to. */
  layer: Layer;
}) {
  const [view, setView] = useState<SettingsView | null>(null);
  const [defaults, setDefaults] = useState<ProviderDefaultsReply | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const scopeKey = JSON.stringify(scope);
  const drawn = useMemo(() => schema.pages.find((p) => p.id === page), [schema, page]);
  const hasDefaults = drawn?.groups.some((group) => group.settings.some((def) => def.default)) ?? false;

  useEffect(() => {
    let live = true;
    setUnread(null);
    Promise.all([readSettings(provider, scope), hasDefaults ? readDefaults(provider, scope) : null])
      .then(([v, d]) => {
        if (!live) return;
        setView(v);
        setDefaults(d);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, scopeKey, hasDefaults, attempt]);

  const change = useCallback(
    async (def: SettingDef, value: unknown) => {
      setBusy(def.key);
      setRefused(null);
      try {
        // A default and a value of the file can change each other.
        if (def.default) {
          setDefaults(await writeDefault(provider, scope, def.default, value === null ? null : asText(value)));
          setView(await readSettings(provider, scope));
        } else {
          setView(await writeSettings(provider, scope, layer, { [def.key]: value }));
          if (hasDefaults) setDefaults(await readDefaults(provider, scope));
        }
      } catch (e) {
        setRefused(said(e));
      } finally {
        setBusy(null);
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [provider, scopeKey, layer, hasDefaults],
  );

  const target = view?.files.find((f) => f.layer === layer);

  if (unread) {
    return <ReadFailed what="Couldn’t load settings." why={unread} onRetry={() => setAttempt((n) => n + 1)} />;
  }
  if (!view || !drawn) {
    return (
      <p className="flex items-center gap-2 p-3 text-sm text-t-tertiary">
        <Spinner /> Loading…
      </p>
    );
  }

  return (
    <div data-testid={`provider-settings-${provider}-${page}`}>
      {drawn.note && <PageNote note={drawn.note} scope={scope} />}
      {refused && (
        <Panel tone="danger" role="alert" className="mb-4 text-sm text-danger">
          {refused}
        </Panel>
      )}
      {drawn.groups.map((group) => {
        const rows = group.settings.filter((s) => !s.scopes || s.scopes.includes(scope.kind));
        if (rows.length === 0) return null;
        return (
          <SettingsGroup key={group.id} title={group.title} description={group.description} data-testid={`settings-group-${group.id}`}>
            {rows.map((def) => {
              const own = def.default ? (defaults && SAVED[def.default](defaults)) : target ? getPath(target.value, def.key) : undefined;
              const inForce = effective(view, schema.layers, def.key);
              const elsewhere = inForce.layer !== null && inForce.layer.id !== layer;
              const id = `setting-${provider}-${def.key.replace(/\W+/g, '-')}`;
              const unset = elsewhere ? `Inherited (${valueName(def.control, inForce.value)})` : providerDefault(def.default === 'model' && !own ? defaults?.defaultModel?.displayName : undefined);
              const wide = def.control.kind === 'list' || def.control.kind === 'map';
              return (
                <SettingRow
                  key={def.key}
                  htmlFor={id}
                  data-testid={`setting-${def.key}`}
                  stack={wide}
                  icon={createElement(providerSettingIcon(def.label, def.control.kind))}
                  label={
                    <span className="flex items-center gap-2">
                      {def.label}
                      {busy === def.key && <Spinner size="2xs" className="text-t-muted" />}
                    </span>
                  }
                  description={
                    <>
                      {def.description}
                      {elsewhere && (
                        <span className="mt-1 block">
                          <Badge variant="secondary" size="sm" >
                            {inForce.layer!.name}: {valueName(def.control, inForce.value)}
                          </Badge>
                        </span>
                      )}
                    </>
                  }
                >
                  <SettingControl def={def} value={own} onChange={(v) => change(def, v)} id={id} scope={scope} provider={provider} defaults={defaults} unset={unset} />
                </SettingRow>
              );
            })}
          </SettingsGroup>
        );
      })}
    </div>
  );
}
