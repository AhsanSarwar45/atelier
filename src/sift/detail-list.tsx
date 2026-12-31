/** Short details of a video, a creator or a topic: an icon and a few words each. */
import type { ComponentPropsWithoutRef, ReactNode } from 'react';

import { cn } from '@/lib/utils';

import type { LucideIcon } from 'lucide-react';

/** The list the details are in. A detail that has no room moves to the next line as a whole. */
export const DetailList = ({ label, className, ...rest }: { label: string } & ComponentPropsWithoutRef<'ul'>) => (
  <ul aria-label={label} className={cn('flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 tabular-nums', className)} {...rest} />
);

export const Detail = ({ icon: Icon, className, children }: { icon: LucideIcon; className?: string; children: ReactNode }) => (
  <li className={cn('flex min-w-0 items-center gap-1.5', className)}>
    <Icon aria-hidden="true" className="size-3.5 shrink-0 opacity-70" />
    {children}
  </li>
);
