/**
 * The parts a settings section is written in: a headed group, and a row that
 * names one setting and holds its control.
 *
 * A row is an icon, a label and a sentence on the left and the control on the
 * right. On a phone the control drops under the words only when it does not fit
 * beside them: a switch, a checkbox or a button stays on the right, a select or
 * a text box goes underneath, in line with the label and as wide as the words. So every setting on every settings screen is laid
 * out by one rule rather than each panel deciding for itself.
 */
import type { ReactNode } from 'react';

import { SettingIcon } from '@/components/settings/setting-icon';
import { Panel } from '@/components/ui/panel';
import { cn } from '@/lib/utils';

export function SettingsGroup({
  title,
  icon,
  description,
  children,
  className,
  actions,
  ...rest
}: {
  title?: string;
  /** Drawn before the title. Without one, the title's own icon is (setting-icons.ts). */
  icon?: ReactNode;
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
            {title && (
              <h2 className="flex min-w-0 items-center gap-2 text-base font-semibold text-t-primary">
                <SettingIcon name={title} icon={icon} />
                {title}
              </h2>
            )}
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
  icon,
  description,
  htmlFor,
  children,
  stack = false,
  className,
  ...rest
}: {
  label: ReactNode;
  /** Drawn before the name. Without one, the name's own icon is (setting-icons.ts). */
  icon?: ReactNode;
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
      data-setting
      data-testid={rest['data-testid']}
      className={cn(
        // The icon is beside the label's first line, wherever a tall control puts that.
        'flex items-baseline gap-3 px-3 py-3',
        className,
      )}
    >
      <SettingIcon name={typeof label === 'string' ? label : undefined} icon={icon} className="relative top-[3px]" />
      <div
        className={cn(
          'flex min-w-0 flex-1 gap-3',
          // The words ask for 12rem; a control that fits beside them stays
          // there, and one that does not wraps onto its own line.
          stack ? 'flex-col' : 'flex-wrap items-center justify-between sm:flex-nowrap',
        )}
      >
        <div className={cn('min-w-0', !stack && 'shrink grow-[999] basis-48 sm:basis-0')}>
          <Label htmlFor={htmlFor} className="block text-sm font-medium text-t-secondary">
            {label}
          </Label>
          {description && <div className="mt-0.5 text-xs text-t-muted">{description}</div>}
        </div>
        {children && (
          // Beside the words the box is as wide as its control, because the
          // words take the spare room; wrapped onto its own line it is the whole
          // line, and a select fills it.
          <div className={cn('flex shrink-0 items-center gap-2', stack ? 'w-full' : 'grow max-sm:[&>[role=combobox]]:w-full sm:justify-end')}>
            {children}
          </div>
        )}
      </div>
    </div>
  );
}
