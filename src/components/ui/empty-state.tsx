/** What a page shows when it has nothing to list: what is missing, and the next step. */
import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

export function EmptyState({ icon, title, description, children, className }: {
  icon?: ReactNode;
  title: string;
  description?: ReactNode;
  /** The next step: a button or a link. */
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn('flex flex-col items-center justify-center gap-3 px-6 py-16 text-center', className)}>
      {icon && (
        <span className="text-t-faint [&>svg]:size-8" aria-hidden="true">
          {icon}
        </span>
      )}
      <div className="max-w-sm">
        <p className="text-sm font-medium text-t-primary">{title}</p>
        {description && <p className="mt-1 text-sm text-t-tertiary">{description}</p>}
      </div>
      {children && <div className="flex flex-wrap justify-center gap-2">{children}</div>}
    </div>
  );
}
