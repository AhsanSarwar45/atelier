/** The kinds of field Sift's settings are made of. */
'use client';

import { useEffect, useId, useState, type ReactNode } from 'react';

import { SettingIcon } from '@/components/settings/setting-icon';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { cn } from '@/lib/utils';

export interface Choice {
  value: string;
  label: string;
}

/** Radix has no empty value, so nothing chosen has one of its own. */
const NONE = '-';

export function Pick({ label, caption, value, choices, onChange, none, disabled, className }: {
  label: string;
  /** Its name inside the field, where nothing else says what the value is. */
  caption?: string;
  value: string | null;
  choices: Choice[];
  onChange: (value: string | null) => void;
  /** What choosing nothing is called, where that is a choice. */
  none?: string;
  disabled?: boolean;
  className?: string;
}) {
  // A value the list no longer has stays in use, so it stays in the list.
  const all = value !== null && !choices.some((one) => one.value === value) ? [...choices, { value, label: value }] : choices;
  return (
    <Select value={value ?? (none ? NONE : '')} onValueChange={(next) => next && onChange(next === NONE ? null : next)} disabled={disabled}>
      <SelectTrigger aria-label={label} className={cn('w-full sm:w-44', className)}>
        {caption ? (
          <span>
            <span className="mr-1.5 text-t-tertiary" aria-hidden="true">
              {caption}
            </span>
            <SelectValue placeholder="Select" />
          </span>
        ) : (
          <SelectValue placeholder="Select" />
        )}
      </SelectTrigger>
      <SelectContent>
        {none && <SelectItem value={NONE}>{none}</SelectItem>}
        {all.map((one) => (
          <SelectItem key={one.value} value={one.value}>
            {one.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

/** A number that is used when the user leaves the field or presses Enter. */
export function NumberField({ label, caption, value, min, max, unit, whole, onChange }: {
  label: string;
  /** Its name where the row does not show it. */
  caption?: string;
  value: number;
  min: number;
  max: number;
  unit?: string;
  /** Has no fraction. */
  whole?: boolean;
  onChange: (value: number) => void;
}) {
  const [typed, setTyped] = useState(String(value));
  useEffect(() => setTyped(String(value)), [value]);
  const use = () => {
    const next = Number(typed.replace('−', '-'));
    if (!typed.trim() || !Number.isFinite(next)) return setTyped(String(value));
    const bounded = Math.min(max, Math.max(min, whole ? Math.round(next) : next));
    setTyped(String(bounded));
    if (bounded !== value) onChange(bounded);
  };
  return (
    <span className="flex items-center gap-2">
      {caption && <span className="text-xs text-t-muted">{caption}</span>}
      <Input
        type="number"
        aria-label={label}
        min={min}
        max={max}
        value={typed}
        containerClassName="w-20"
        className="tabular-nums"
        onChange={(event) => setTyped(event.target.value)}
        onBlur={use}
        onKeyDown={(event) => event.key === 'Enter' && use()}
      />
      {unit && <span className="text-sm text-t-tertiary">{unit}</span>}
    </span>
  );
}

/** One setting whose controls belong together under its name. */
export function Named({ name, icon, description, children, className }: {
  name: string;
  /** Without one, the name's own icon is drawn (setting-icons.ts). */
  icon?: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  const id = useId();
  return (
    <div role="group" aria-labelledby={id} className={cn('flex items-baseline gap-3 px-3 py-3', className)}>
      <SettingIcon name={name} icon={icon} className="relative top-[3px]" />
      <div className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <div className="min-w-0 flex-1 basis-40">
          <div id={id} className="text-sm font-medium text-t-secondary">
            {name}
          </div>
          {description && <div className="mt-0.5 text-xs text-t-muted">{description}</div>}
        </div>
        {/* One group, so that a state is never in another line than its button. */}
        <div className="flex items-center gap-3">{children}</div>
      </div>
    </div>
  );
}
