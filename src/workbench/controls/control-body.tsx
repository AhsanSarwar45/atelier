'use client';

import { useState } from 'react';

import dynamic from 'next/dynamic';

import { ErrorBoundary } from '@/components/error-boundary';
import type { ControlWidget } from '@/workbench/chat-widgets';
import { ConnectorControl } from '@/workbench/controls/connector-control';
import { loadedSettingsPage, loadSettingsPage } from '@/workbench/controls/load-settings';
import { McpServerControl, ProjectServerControl } from '@/workbench/controls/mcp-server-control';
import { PluginControl } from '@/workbench/controls/plugin-control';
import type { AppControl } from '@/workbench/controls/types';
import type { Provider } from '@/workbench/protocol';

// Every settings page there is, so it is loaded when a chat first shows one.
const LazySettingsPage = dynamic(loadSettingsPage, {
  loading: () => <p className="text-sm text-t-tertiary">Loading…</p>,
});

function SettingsPageControl({ href }: { href: string }) {
  // A freshly mounted lazy component can suspend even for a cached module.
  // Choose once so finishing a load never remounts a form being edited.
  const [Page] = useState(() => loadedSettingsPage() ?? LazySettingsPage);
  return <Page href={href} />;
}

/**
 * The page a control lives on, its `{param}`s filled in. A query value a
 * widget does not name (one drawn before the param existed) is left out, so
 * the page uses its own default rather than an empty value.
 */
function controlLink(widget: ControlWidget, control: AppControl | undefined): string {
  return (control?.link ?? '/settings')
    .replace(/\{(\w+)\}/g, (_, name: string) => encodeURIComponent(widget.params?.[name] ?? ''))
    // A parameter that was not named.
    .replace(/\+(?=&|$)/g, '')
    .replace(/[?&]\w+=(?=&|$)/g, '')
    .replace(/^([^?]*)&/, '$1?');
}

/** One connector, server or plugin with what it needs; every other control is the settings page its link opens. */
function Body({ widget, link }: { widget: ControlWidget; link: string }) {
  const params = widget.params ?? {};
  if (widget.control === 'connector') return <ConnectorControl id={params.id} />;
  if (widget.control === 'mcp.server') return <McpServerControl provider={params.provider as Provider} id={params.id} account={params.account} />;
  if (widget.control === 'mcp.project-server') return <ProjectServerControl provider={params.provider as Provider} project={params.project} id={params.id} account={params.account} />;
  if (widget.control === 'plugin') return <PluginControl provider={params.provider as Provider} id={params.id} account={params.account} />;
  return <SettingsPageControl href={link} />;
}

/** A control's live body, then the link to its page; the link stays if the body fails. */
export function ControlBody({ widget, control }: { widget: ControlWidget; control: AppControl | undefined }) {
  const link = controlLink(widget, control);
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <ErrorBoundary label="This control">
        {control && <Body widget={widget} link={link} />}
      </ErrorBoundary>
      <a href={link} className="inline-flex items-center self-start text-sm font-medium text-info underline-offset-4 hover:underline [@media(pointer:coarse)]:-my-2.5">
        Open in settings
      </a>
    </div>
  );
}
