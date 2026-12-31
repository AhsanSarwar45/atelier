/** The fields of a custom MCP server: an address with headers, or a command with variables. */
'use client';

import { useId, useState } from 'react';

import { Globe, Plus, SquareTerminal, Trash2 } from 'lucide-react';

import { Segments, SheetHeading } from '@/components/settings/connectors/access-control';
import { joinCommand, splitCommand } from '@/components/settings/connectors/pasted';
import { SecretInput, TextField } from '@/components/settings/connectors/sign-in-form';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import type { CustomServer } from '@/workbench/connectors';

/** A header or a variable. A server of the catalogue says which ones it wants, and what for. */
interface Pair {
  name: string;
  value: string;
  /** It cannot be left empty, and its name is fixed. */
  required?: boolean;
  hint?: string;
}

export interface CustomDraft {
  name: string;
  how: 'address' | 'command';
  url: string;
  headers: Pair[];
  command: string;
  args: string;
  env: Pair[];
}

export const NO_SERVER: CustomDraft = { name: '', how: 'address', url: '', headers: [], command: '', args: '', env: [] };

function pairs(values: Record<string, string> | undefined, needs: Pair[] = []): Pair[] {
  const given = Object.entries(values ?? {}).map(([name, value]) => ({ name, value }));
  return [...needs.map((need) => ({ ...need, value: values?.[need.name] ?? '' })), ...given.filter(({ name }) => !needs.some((need) => need.name === name))];
}

/** `needs`: the variables or the headers it does not work without. The sign-in page of a server gives the Authorization header too. */
export function draftOf(server: CustomServer, needs: { name: string; description?: string }[] = []): CustomDraft {
  const remote = server.url !== undefined;
  const wanted = needs.map(({ name, description }) => ({ name, value: '', required: !remote || name.toLowerCase() !== 'authorization', hint: description }));
  return {
    name: server.name,
    how: remote ? 'address' : 'command',
    url: server.url ?? '',
    headers: pairs(server.headers, remote ? wanted : []),
    command: joinCommand(server.command ? [server.command] : []),
    args: joinCommand(server.args ?? []),
    env: pairs(server.env, remote ? [] : wanted),
  };
}

function values(rows: Pair[]): Record<string, string> {
  return Object.fromEntries(rows.filter(({ name }) => name.trim()).map(({ name, value }) => [name.trim(), value]));
}

/** The server the fields describe, or null while something is missing. */
export function serverOf(draft: CustomDraft): CustomServer | null {
  const name = draft.name.trim();
  const rows = draft.how === 'address' ? draft.headers : draft.env;
  if (!name || rows.some((row) => row.required && !row.value.trim())) return null;
  if (draft.how === 'address') {
    const url = draft.url.trim();
    return /^https?:\/\/[^\s/]/i.test(url) ? { name, url, headers: values(rows.filter(({ value }) => value.trim())) } : null;
  }
  // The whole line can be typed into the first field.
  const [command, ...first] = splitCommand(draft.command);
  return command ? { name, command, args: [...first, ...splitCommand(draft.args)], env: values(rows) } : null;
}

export function CustomForm({ draft, onChange }: { draft: CustomDraft; onChange: (draft: CustomDraft) => void }) {
  const set = (part: Partial<CustomDraft>) => onChange({ ...draft, ...part });
  return (
    <section className="space-y-4" data-testid="connector-custom-form">
      <TextField label="Name" value={draft.name} onChange={(name) => set({ name })} mono={false} testId="connector-custom-name" />
      <Segments
        label="Kind"
        value={draft.how}
        onChange={(how) => set({ how })}
        options={[
          { value: 'address', label: 'Address', icon: Globe },
          { value: 'command', label: 'Command', icon: SquareTerminal },
        ]}
        testId="connector-custom-kind"
      />
      {draft.how === 'address' ? (
        <>
          <TextField label="Address" value={draft.url} onChange={(url) => set({ url })} placeholder="https://" testId="connector-custom-url" />
          <Pairs title="Headers" one="header" icon={Globe} rows={draft.headers} onChange={(headers) => set({ headers })} testId="connector-headers" />
        </>
      ) : (
        <>
          <TextField label="Command" value={draft.command} onChange={(command) => set({ command })} placeholder="npx" testId="connector-custom-command" />
          <TextField label="Arguments" value={draft.args} onChange={(args) => set({ args })} testId="connector-custom-args" />
          <Pairs title="Environment variables" one="variable" icon={SquareTerminal} rows={draft.env} onChange={(env) => set({ env })} testId="connector-env" />
        </>
      )}
    </section>
  );
}

function Pairs({ title, one, icon, rows, onChange, testId }: { title: string; one: string; icon: typeof Globe; rows: Pair[]; onChange: (rows: Pair[]) => void; testId: string }) {
  const heading = useId();
  /** The row that was just added gets the focus. */
  const [added, setAdded] = useState(-1);
  const set = (at: number, part: Partial<Pair>) => onChange(rows.map((row, i) => (i === at ? { ...row, ...part } : row)));

  return (
    <div className="space-y-2" role="group" aria-labelledby={heading} data-testid={testId}>
      <SheetHeading id={heading} icon={icon}>
        {title}
      </SheetHeading>
      {rows.length > 0 && (
        <ul className="space-y-2">
          {rows.map((row, i) => (
            // The place in the list is the row: its name changes while it is typed.
            <li key={i} className="space-y-1">
              <div className="flex items-start gap-2">
                <div className="grid min-w-0 flex-1 gap-2 sm:grid-cols-2">
                  <Input
                    value={row.name}
                    readOnly={row.required}
                    autoFocus={i === added}
                    onChange={(e) => set(i, { name: e.target.value })}
                    placeholder="Name"
                    aria-label={`Name of ${one} ${i + 1}`}
                    autoComplete="off"
                    spellCheck={false}
                    className="font-mono"
                    data-testid={`${testId}-name-${i}`}
                  />
                  <SecretInput name={row.name.trim() || `Value of ${one} ${i + 1}`} labelled={false} value={row.value} onChange={(value) => set(i, { value })} placeholder="Value" testId={`${testId}-value-${i}`} />
                </div>
                {row.required ? (
                  <span className="size-9 shrink-0" aria-hidden="true" />
                ) : (
                  <Button type="button" variant="ghost" mode="icon" size="md" aria-label={`Remove ${row.name.trim() || `${one} ${i + 1}`}`} onClick={() => onChange(rows.filter((_, at) => at !== i))}>
                    <Trash2 />
                  </Button>
                )}
              </div>
              {row.hint && <p className="text-xs text-t-muted">{row.hint}</p>}
            </li>
          ))}
        </ul>
      )}
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={() => {
          setAdded(rows.length);
          onChange([...rows, { name: '', value: '' }]);
        }}
        data-testid={`${testId}-add`}
      >
        <Plus /> Add {one}
      </Button>
    </div>
  );
}
