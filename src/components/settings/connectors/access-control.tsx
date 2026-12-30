/** Whether agents may only read with a connector, or change things too. */
'use client';

import { Eye, KeyRound, Pencil } from 'lucide-react';

import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import type { ConnectorAccess } from '@/workbench/connectors';

/** The heading of one part of a sheet. */
export function SheetHeading({ icon: Icon, children, id }: { icon: typeof KeyRound; children: string; id?: string }) {
  return (
    <h3 id={id} className="flex items-center gap-2 text-sm font-semibold text-t-primary">
      <Icon className="size-4 shrink-0 text-t-tertiary" aria-hidden="true" />
      {children}
    </h3>
  );
}

/** A choice between a few, each as wide as the others. */
export function Segments<T extends string>({
  label,
  value,
  options,
  onChange,
  testId,
}: {
  label: string;
  value: T;
  options: { value: T; label: string; icon?: typeof KeyRound }[];
  onChange: (value: T) => void;
  testId: string;
}) {
  return (
    <ToggleGroup type="single" size="sm" value={value} onValueChange={(next) => onChange(next as T)} aria-label={label} className="w-full gap-1 rounded-lg bg-muted p-1" data-testid={testId}>
      {options.map(({ value: each, label: words, icon: Icon }) => (
        <ToggleGroupItem
          key={each}
          value={each}
          className="min-w-0 flex-1 text-t-tertiary data-[state=on]:bg-background data-[state=on]:text-t-primary data-[state=on]:hover:bg-background data-[state=on]:hover:text-t-primary"
          data-testid={`${testId}-${each}`}
        >
          {Icon && <Icon aria-hidden="true" />}
          <span className="truncate">{words}</span>
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}

export function AccessControl({ value, onChange, note }: { value: ConnectorAccess; onChange: (value: ConnectorAccess) => void; note?: string | null }) {
  return (
    <section className="space-y-2">
      <SheetHeading icon={KeyRound}>Access</SheetHeading>
      <Segments
        label="Access"
        value={value}
        onChange={onChange}
        options={[
          { value: 'read', label: 'Read only', icon: Eye },
          { value: 'write', label: 'Read and write', icon: Pencil },
        ]}
        testId="connector-access"
      />
      {note && <p className="text-xs text-t-muted">{note}</p>}
    </section>
  );
}
