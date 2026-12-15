'use client';

import type { ReactNode } from 'react';

import { ErrorBoundary } from '@/components/error-boundary';
import { AboutSettings } from '@/components/settings/about-settings';
import { AccountsSettings } from '@/workbench/accounts-settings';
import type { ControlWidget } from '@/workbench/chat-widgets';
import { CommitMessageSettings } from '@/workbench/commit-message-settings';
import { McpServerControl } from '@/workbench/controls/mcp-server-control';
import { PluginControl } from '@/workbench/controls/plugin-control';
import { APP_CONTROLS } from '@/workbench/controls.generated';
import { LimitSettings } from '@/workbench/limit-settings';
import { MemorySettings } from '@/workbench/memory-settings';
import { NewChatSettings } from '@/workbench/new-chat-settings';
import type { Provider } from '@/workbench/protocol';
import { SearchSettings } from '@/workbench/search-settings';

/** The settings page's own form for each group a `setting` control names. */
const GROUPS: Record<string, () => ReactNode> = {
  'new-chat': () => <NewChatSettings />,
  search: () => <SearchSettings />,
  memory: () => <MemorySettings />,
  update: () => <AboutSettings />,
  'commit-message': () => <CommitMessageSettings />,
  limits: () => <LimitSettings />,
};

/** The settings section that shows each group, for `/settings?group=…` (controls.rs SETTING_GROUPS). */
export const GROUP_SECTION: Record<string, string> = {
  'new-chat': 'accounts',
  search: 'search',
  memory: 'memory',
  update: 'about',
  'commit-message': 'git',
  limits: 'limits',
};

/**
 * The page a control lives on, its `{param}`s filled in. A query value a
 * widget does not name (one drawn before the param existed) is left out, so
 * the page uses its own default rather than an empty value.
 */
export function controlLink(widget: ControlWidget): string {
  const control = APP_CONTROLS.find((c) => c.id === widget.control);
  return (control?.link ?? '/settings')
    .replace(/\{(\w+)\}/g, (_, name: string) => encodeURIComponent(widget.params?.[name] ?? ''))
    .replace(/[?&]\w+=(?=&|$)/g, '')
    .replace(/^([^?]*)&/, '$1?');
}

function Body({ widget }: { widget: ControlWidget }) {
  const params = widget.params ?? {};
  if (widget.control === 'mcp.server') return <McpServerControl provider={params.provider as Provider} id={params.id} account={params.account} />;
  if (widget.control === 'plugin') return <PluginControl provider={params.provider as Provider} id={params.id} account={params.account} />;
  if (widget.control === 'account') return <AccountsSettings />;
  if (widget.control === 'setting') {
    const group = GROUPS[params.group];
    // The group's own bottom margin is for a page of groups; here the link follows.
    return group ? <div data-testid={`settings-group-${params.group}`} className="[&>section]:mb-0">{group()}</div> : null;
  }
  const control = APP_CONTROLS.find((c) => c.id === widget.control);
  return control ? <p className="text-sm text-t-tertiary">{control.summary}</p> : null;
}

/** A control's live body, then the link to its page; the link stays if the body fails. */
export function ControlBody({ widget }: { widget: ControlWidget }) {
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <ErrorBoundary label="This control">
        <Body widget={widget} />
      </ErrorBoundary>
      <a href={controlLink(widget)} className="self-start text-sm font-medium text-info underline-offset-4 hover:underline">
        Open in settings
      </a>
    </div>
  );
}
