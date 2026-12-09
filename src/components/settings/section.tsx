/**
 * The parts a settings section is written in: a headed group, and a row that
 * names one setting and holds its control.
 *
 * A row is a label and a sentence on the left and the control on the right.
 * On a phone the control drops under them only when it does not fit beside
 * them: a switch, a checkbox or a button stays on the right, a select or a
 * text box goes underneath. So every setting on every settings screen is laid
 * out by one rule rather than each panel deciding for itself.
 */
import type { ReactNode } from 'react';

import { Panel } from '@/components/ui/panel';
import { cn } from '@/lib/utils';

export function SettingsGroup({
  title,
  description,
  children,
  className,
  actions,
  ...rest
}: {
  title?: string;
  description?: ReactNode;
  children: ReactNode;
  className?: string;
  /** Controls beside the heading: a refresh, an add. */
  actions?: ReactNode;
  'data-testid'?: string;
}) {
  return (
    <section className={cn('mb-8', className)} data-testid={rest['data-testid']}>
      {(title || actions) && (
        // The heading shares its line with the actions and the description
        // has the full width under both, so on a phone the actions do not
        // squeeze the description into a column of short lines.
        <div className="mb-3">
          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
            {title && <h2 className="min-w-0 text-base font-semibold text-t-primary">{title}</h2>}
            {actions && <div className="ml-auto flex shrink-0 items-center gap-2">{actions}</div>}
          </div>
          {description && <p className="mt-0.5 text-sm text-t-tertiary">{description}</p>}
        </div>
      )}
      <Panel inset="none" className="divide-y divide-border/40">
        {children}
      </Panel>
    </section>
  );
}

export function SettingRow({
  label,
  description,
  htmlFor,
  children,
  stack = false,
  className,
  ...rest
}: {
  label: ReactNode;
  description?: ReactNode;
  /** The control's id, so the label focuses it. */
  htmlFor?: string;
  children?: ReactNode;
  /** Always put the control under the words — for a wide control such as a list or a text box. */
  stack?: boolean;
  className?: string;
  'data-testid'?: string;
}) {
  const Label = htmlFor ? 'label' : 'div';
  return (
    <div
      data-testid={rest['data-testid']}
      className={cn(
        'flex gap-3 px-3 py-3',
        // The words ask for 12rem; a control that fits beside them stays
        // there, and one that does not wraps onto its own line.
        stack ? 'flex-col' : 'flex-wrap items-center justify-between sm:flex-nowrap',
        className,
      )}
    >
      <div className={cn('min-w-0', stack ? 'flex-1' : 'shrink grow-[999] basis-48 sm:basis-0')}>
        <Label htmlFor={htmlFor} className="block text-sm font-medium text-t-secondary">
          {label}
        </Label>
        {description && <div className="mt-0.5 text-xs text-t-muted">{description}</div>}
      </div>
      {children && (
        // Beside the words the box is as wide as its control, because the
        // words take the spare room; wrapped onto its own line it is the whole
        // line, so a control that asks for the full width gets it.
        <div className={cn('flex shrink-0 items-center gap-2', stack ? 'w-full' : 'grow sm:justify-end')}>
          {children}
        </div>
      )}
    </div>
  );
}
