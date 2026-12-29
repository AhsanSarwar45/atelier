/** The icon before the name of a settings page, tab, group or setting. */
import { createElement, type ReactNode } from 'react';

import { settingIcon } from '@/components/settings/setting-icons';
import { cn } from '@/lib/utils';

/** `icon` replaces the name's own icon; null draws none. */
export function SettingIcon({ name, icon, className }: { name?: string; icon?: ReactNode; className?: string }) {
  const own = settingIcon(name);
  const drawn = icon === undefined ? own && createElement(own) : icon;
  if (!drawn) return null;
  return (
    <span aria-hidden="true" className={cn('shrink-0 text-t-muted [&>svg]:size-4', className)}>
      {drawn}
    </span>
  );
}
