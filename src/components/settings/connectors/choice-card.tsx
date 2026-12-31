/** The cards Add connector offers its choices on. */
import type { ReactNode } from 'react';

import { Check, ChevronRight, type LucideIcon } from 'lucide-react';

import { BuiltIn } from '@/components/settings/connectors/parts';
import { Panel } from '@/components/ui/panel';

/** The place of an icon, for a choice that has no picture of its own. */
export function Tile({ icon: Icon }: { icon: LucideIcon }) {
  return (
    <span aria-hidden="true" className="flex size-8 shrink-0 items-center justify-center rounded-md bg-surface-overlay text-t-secondary">
      <Icon className="size-4" />
    </span>
  );
}

/** One thing that can be chosen. */
export function Card({
  icon,
  name,
  by,
  description,
  mark,
  onClick,
  testId,
}: {
  icon: ReactNode;
  name: string;
  /** Who publishes it. */
  by?: string;
  description?: string;
  mark?: 'connected' | 'builtIn';
  onClick: () => void;
  testId: string;
}) {
  return (
    <Panel tone="frame" asChild>
      <button
        type="button"
        onClick={onClick}
        className="flex min-h-14 w-full items-center gap-3 py-2.5 text-left transition-colors hover:bg-accent/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        data-testid={testId}
      >
        {icon}
        <span className="min-w-0 flex-1">
          <span className="flex items-baseline gap-2">
            <span className="truncate text-sm font-medium text-t-primary">{name}</span>
            {by && <span className="min-w-12 shrink-[2] truncate text-xs text-t-muted">{by}</span>}
          </span>
          {description && <span className="block truncate text-xs text-t-muted">{description}</span>}
        </span>
        {mark === 'connected' && (
          <span className="flex shrink-0 items-center gap-1 text-xs text-t-tertiary">
            <Check className="size-3.5 text-success" aria-hidden="true" />
            Connected
          </span>
        )}
        {mark === 'builtIn' ? (
          <BuiltIn />
        ) : (
          !mark && <ChevronRight className="size-4 shrink-0 text-t-muted" aria-hidden="true" />
        )}
      </button>
    </Panel>
  );
}
