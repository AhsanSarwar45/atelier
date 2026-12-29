/**
 * The tabs of one settings page. The open tab is the caller's, because it is
 * in the address. A phone has no room for a row of them, so there it is one
 * select naming the open tab.
 */
'use client';

import type { ReactNode } from 'react';

import { SettingIcon } from '@/components/settings/setting-icon';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';

export interface PageTabDef {
  id: string;
  label: string;
}

export function PageTabs({
  name,
  kind = 'settings',
  tab,
  onOpen,
  children,
  tabs,
}: {
  /** The page the tabs are on, for its test ids. */
  name: string;
  kind?: 'settings' | 'provider';
  tab: string;
  onOpen: (tab: string) => void;
  children?: ReactNode;
  tabs: readonly PageTabDef[];
}) {
  return (
    <Tabs value={tab} onValueChange={onOpen}>
      <div className="flex flex-col gap-1 sm:hidden">
        <span className="text-xs font-medium text-t-tertiary">Page</span>
        <Select value={tab} onValueChange={onOpen}>
          <SelectTrigger className="w-full" aria-label="Page" data-testid={`${kind}-page-${name}`}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {tabs.map((t) => (
              <SelectItem key={t.id} value={t.id} data-testid={`${kind}-page-${t.id}`}>
                <span className="flex items-center gap-2">
                  <SettingIcon name={t.label} />
                  {t.label}
                </span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <TabsList className="hidden sm:inline-flex sm:h-9 sm:w-auto" data-testid={`${kind}-tabs-${name}`}>
        {tabs.map((t) => (
          <TabsTrigger key={t.id} value={t.id} className="gap-1.5" data-testid={`${kind}-tab-${t.id}`}>
            <SettingIcon name={t.label} className="text-current" />
            {t.label}
          </TabsTrigger>
        ))}
      </TabsList>
      <div className="mt-4">{children}</div>
    </Tabs>
  );
}
