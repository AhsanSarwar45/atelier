/**
 * A project's settings: the same sectioned screen as Settings, over the
 * project, with the section in the address (`&settings=<id>`).
 *
 * Each provider's section is that provider's panels pointed at the project's
 * own files rather than an account's; its Files section is the agent files
 * browser scoped to this project (bw-2t1c.10).
 */
'use client';

import { useCallback, useEffect, useMemo, useState } from 'react';

import { useRouter } from 'next/navigation';

import { Archive, ArchiveRestore, BookMarked, Eye, FolderSearch, NotebookPen, Save, ScrollText, ListChecks, Settings2, Tag, Trash2, Workflow } from 'lucide-react';

import { AgentFilesBrowser } from '@/components/agent-files-browser';
import { FolderBrowser } from '@/components/folder-browser';
import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { ChatNameEditor } from '@/components/settings/chat-name-editor';
import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { DetailHeader, StateDot } from '@/components/settings/library-list';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { useProviderSchema } from '@/components/settings/provider-schema';
import { ProviderTabs, SchemaState, providerSections, providerTabs } from '@/components/settings/provider-section';
import type { Scope } from '@/components/settings/provider-settings-api';
import { ProviderSettingsPanel } from '@/components/settings/provider-settings-panel';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { SettingsScreen, type SettingsSectionDef } from '@/components/settings/settings-screen';
import { SharedLibrary } from '@/components/settings/shared-library';
import { TaskTypesSettings } from '@/components/settings/task-types-settings';
import { TasksSwitch } from '@/components/settings/tasks-switch';
import { TopicsSettings } from '@/components/settings/topics-settings';
import { WatcherPresetsSettings } from '@/components/settings/watcher-presets-settings';
import { WorkflowsSettings } from '@/components/settings/workflows-settings';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { useToast } from '@/hooks/use-toast';
import * as api from '@/lib/api';
import type { ChatNamePart, ManifestStorage, ProjectManifest } from '@/lib/api';
import { updateProject } from '@/lib/db';
import { readNewChatDefaults } from '@/workbench/new-chat-defaults';
import type { Provider } from '@/workbench/protocol';
import { useProvider, useProviderList, useProviderName } from '@/workbench/providers';

const SECTIONS: SettingsSectionDef[] = [
  { id: 'project', label: 'Project', hint: 'Name, folder', icon: <Settings2 /> },
  { id: 'library', label: 'Agent guidance', hint: 'Instructions, skills, commands', icon: <NotebookPen /> },
  { id: 'chat-names', label: 'Chat names', hint: 'Template', icon: <Tag /> },
  { id: 'task-types', label: 'Tasks', hint: 'Use tasks, types', icon: <ListChecks /> },
  { id: 'workflows', label: 'Workflows', hint: 'Triggers, stages', icon: <Workflow /> },
  { id: 'topics', label: 'Topics', hint: 'Ledgers', icon: <BookMarked /> },
  { id: 'watchers', label: 'Watchers', hint: 'Presets', icon: <Eye /> },
];

const FILES: SettingsSectionDef = { id: 'files', label: 'Agent files', hint: 'Project settings', icon: <ScrollText /> };

export interface ProjectSettingsScreenProps {
  projectId: string;
  projectName: string;
  projectPath: string;
  projectLocalPath?: string;
  archivedAt?: string;
  /** The open section, or null for the list on a phone and the first section on a desk. */
  section: string | null;
  /** Which provider tab is open inside a provider section. */
  tab: string | null;
  onOpen: (section: string | null) => void;
  /** Opens a tab, and on it the page of one item, when one is named. */
  onTab: (tab: string, item?: string) => void;
  /** The plugin or server whose page is open on the current tab. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** Where the arrow goes when nothing of ours is behind. */
  backHref: string;
  /** How many entries this visit to the settings pushed, so the arrow steps over all of them. */
  backSteps?: number | (() => number);
  onUpdated: () => void;
  /** Called after the project was archived, restored or deleted, so the caller can leave. */
  onGone?: () => void;
}

/**
 * A project's MCP servers as one account's chats get them.
 *
 * Which servers load, whether the folder is trusted and whether a server is
 * signed in all live in the account's own files, so the list is drawn for one
 * account: the one new chats open on, unless another is picked here.
 */
function ProjectMcp({
  provider,
  folder,
  item,
  onItem,
  onPlugin,
}: {
  provider: Provider;
  folder: string;
  item?: string | null;
  onItem?: (item: string | null) => void;
  onPlugin?: (plugin: string) => void;
}) {
  const { profiles } = useProfiles(provider);
  const [chosen, setChosen] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let live = true;
    readNewChatDefaults()
      .then((d) => live && setChosen((c) => c ?? d.profiles[provider] ?? null))
      .catch(() => undefined)
      .finally(() => live && setReady(true));
    return () => {
      live = false;
    };
  }, [provider]);
  const scope: Scope = useMemo(() => ({ kind: 'project', projectPath: folder, profileId: chosen ?? undefined }), [folder, chosen]);
  if (!ready) return <Spinner />;
  return (
    <div className="space-y-4">
      {profiles && profiles.length > 1 && (
        <div className="flex items-center gap-3">
          <span className="text-xs font-medium text-t-tertiary">Account</span>
          <AccountPicker provider={provider} profiles={profiles} value={chosen} onChange={setChosen} />
        </div>
      )}
      <McpServersPanel provider={provider} scope={scope} item={item} onItem={onItem} onPlugin={onPlugin} />
    </div>
  );
}

/** What one provider has to set for this project. */
function ProjectProvider({
  provider,
  folder,
  tab,
  onTab,
  item,
  onItem,
}: Pick<ProjectSettingsScreenProps, 'tab' | 'onTab' | 'item' | 'onItem'> & { provider: Provider; folder: string }) {
  const info = useProvider(provider);
  const name = useProviderName(provider);
  const { schema, unread, retry } = useProviderSchema(provider);
  const [chosen, setChosen] = useState<string | null>(null);
  const scope: Scope = useMemo(() => ({ kind: 'project', projectPath: folder }), [folder]);
  if (!schema) return <SchemaState schema={schema} unread={unread} onRetry={retry} />;
  const tabs = providerTabs(info, schema, 'project');
  if (!tabs.length) return <p className="text-sm text-t-tertiary">{name} has no project settings.</p>;
  const known = tabs.some((t) => t.id === tab) ? tab! : tabs[0].id;
  const files = schema.writes.project;
  const layer = (files.find((f) => f.layer === chosen) ?? files[0])?.layer;
  return (
    <div className="space-y-4" data-testid={`project-provider-${provider}`}>
      {files.length > 1 && (
        <div className="flex items-center gap-3">
          <span className="text-xs font-medium text-t-tertiary">File</span>
          <Select value={layer} onValueChange={setChosen}>
            <SelectTrigger className="w-36" aria-label="Settings file" data-testid="settings-file">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {files.map((f) => (
                <SelectItem key={f.layer} value={f.layer}>
                  {f.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}
      <ProviderTabs provider={provider} tab={known} onOpen={(t) => onTab(t)} tabs={tabs}>
        {known === 'mcp' ? (
          <ProjectMcp
            provider={provider}
            folder={folder}
            item={item}
            onItem={onItem}
            onPlugin={tabs.some((t) => t.id === 'plugins') ? (p) => onTab('plugins', p) : undefined}
          />
        ) : known === 'plugins' ? (
          <ExtensionsPanel
            provider={provider}
            scope={scope}
            item={item}
            onItem={onItem}
            onServer={tabs.some((t) => t.id === 'mcp') ? (s) => onTab('mcp', s) : undefined}
          />
        ) : (
          layer && <ProviderSettingsPanel provider={provider} schema={schema} scope={scope} page={known} layer={layer} />
        )}
      </ProviderTabs>
    </div>
  );
}

export function ProjectSettingsScreen({
  projectId,
  projectName,
  projectPath,
  projectLocalPath,
  archivedAt,
  section,
  tab,
  onOpen,
  onTab,
  item,
  onItem,
  backHref,
  backSteps,
  onUpdated,
  onGone,
}: ProjectSettingsScreenProps) {
  const router = useRouter();
  const { toast } = useToast();
  const [name, setName] = useState(projectName);
  const [path, setPath] = useState(projectPath);
  const [browsing, setBrowsing] = useState<'path' | null>(null);
  const [browserPath, setBrowserPath] = useState('');
  const [saving, setSaving] = useState(false);
  const [askingDelete, setAskingDelete] = useState(false);
  const [manifest, setManifest] = useState<ProjectManifest | null>(null);
  const [instructions, setInstructions] = useState('');
  const [savedInstructions, setSavedInstructions] = useState('');
  const [saved, setSaved] = useState<string>('');
  const [storage, setStorage] = useState<ManifestStorage>('personal');
  const [storedAs, setStoredAs] = useState<ManifestStorage>('personal');
  const { providers, read } = useProviderList();
  const ofProviders = useMemo(() => providerSections(providers, 'Project settings'), [providers]);
  const folder = projectLocalPath || projectPath;

  useEffect(() => {
    setName(projectName);
    setPath(projectPath);
    api.projects
      .settings(projectId)
      .then((answer) => {
        setManifest(answer.manifest);
        setSaved(JSON.stringify(answer.manifest));
        setInstructions(answer.instructions || '');
        setSavedInstructions(answer.instructions || '');
        setStorage(answer.storage);
        setStoredAs(answer.storage);
      })
      .catch(() => setManifest(null));
  }, [projectId, projectName, projectPath]);

  const dirty =
    name.trim() !== projectName ||
    path.trim() !== projectPath ||
    storage !== storedAs ||
    instructions !== savedInstructions ||
    (manifest !== null && JSON.stringify(manifest) !== saved);

  const save = useCallback(async () => {
    const trimmedName = name.trim();
    const trimmedPath = path.trim().replace(/\\/g, '/');
    if (!trimmedName) {
      toast({ title: 'Enter a project name', variant: 'destructive' });
      return;
    }
    setSaving(true);
    try {
      if (manifest) {
        const updated = { ...manifest, project: { ...manifest.project, display_name: trimmedName } };
        const answer = await api.projects.updateSettings(projectId, updated, instructions);
        if (answer.storage !== storage) await api.projects.moveSettings(projectId, storage);
        setManifest(updated);
        setSaved(JSON.stringify(updated));
        setInstructions(answer.instructions || '');
        setSavedInstructions(answer.instructions || '');
        setStoredAs(storage);
      }
      await updateProject({
        id: projectId,
        ...(trimmedName !== projectName && { name: trimmedName }),
        ...(trimmedPath !== projectPath && { path: trimmedPath }),
      });
      toast({ title: 'Saved' });
      onUpdated();
    } catch (err) {
      toast({ title: "Couldn't save", description: err instanceof Error ? err.message : String(err), variant: 'destructive' });
    } finally {
      setSaving(false);
    }
  }, [name, path, manifest, instructions, storage, projectId, projectName, projectPath, toast, onUpdated]);

  const leave = useCallback(
    async (act: () => Promise<void>, done: string) => {
      try {
        await act();
        toast({ title: done });
        onGone?.();
        router.push('/');
      } catch (err) {
        toast({ title: 'Action failed', description: err instanceof Error ? err.message : String(err), variant: 'destructive' });
      }
    },
    [router, toast, onGone],
  );

  const patch = <K extends keyof ProjectManifest>(key: K, value: Partial<ProjectManifest[K]>) =>
    setManifest((m) => (m ? { ...m, [key]: { ...(m[key] as object), ...(value as object) } } : m));

  // An empty template is no template: the key leaves the manifest, so
  // clearing it reads as unchanged from a project that never had one.
  const setChatName = (parts: ChatNamePart[]) =>
    setManifest((m) => {
      if (!m) return m;
      const { chat_name: _dropped, ...rest } = m;
      return parts.length ? { ...rest, chat_name: { parts } } : rest;
    });

  // `workflow` and `review` contained the retired board's settings; an old link to
  // either opens the project section, where the summary they shared now lives.
  const shown = section === 'instructions' ? 'library' : section === 'workflow' || section === 'review' ? 'project' : section;
  const sections = [...SECTIONS, ...ofProviders, FILES];
  const open = shown ?? 'project';

  const pathField = (label: string, id: string, value: string, onChange: (v: string) => void, key: 'path') => (
    <SettingRow label={label} htmlFor={id} stack>
      {browsing === key ? (
        <div className="w-full space-y-2">
          <FolderBrowser
            currentPath={browserPath}
            onPathChange={setBrowserPath}
            onSelectPath={(picked) => {
              onChange(picked);
              setBrowsing(null);
            }}
          />
          <Button type="button" variant="ghost" size="sm" onClick={() => setBrowsing(null)}>
            Type it instead
          </Button>
        </div>
      ) : (
        <div className="flex w-full gap-2">
          <Input tail id={id} value={value} onChange={(e) => onChange(e.target.value)} className="font-mono text-xs" />
          <Button
            type="button"
            variant="outline"
            size="md"
            aria-label="Browse folders"
            onClick={() => {
              setBrowserPath(value || '');
              setBrowsing(key);
            }}
          >
            <FolderSearch className="size-4" />
          </Button>
        </div>
      )}
    </SettingRow>
  );

  const saveButton = (
    <Button size="sm" className="ml-auto" disabled={!dirty || saving} onClick={() => void save()} data-testid="project-settings-save">
      {saving && <Spinner />} Save
    </Button>
  );

  return (
    <SettingsScreen
      title={projectName}
      backHref={backHref}
      backSteps={backSteps}
      sections={sections}
      section={shown}
      waiting={Boolean(shown) && !sections.some((s) => s.id === shown) && read !== 'ready'}
      onOpen={onOpen}
      wide={open === 'library'}
      fill={open === 'files'}
      bar={dirty || saving ? saveButton : null}
    >
      {open === 'project' && (
        <>
          <SettingsGroup data-testid="project-general">
            <SettingRow label="Name" htmlFor="settings-name">
              <Input id="settings-name" value={name} onChange={(e) => setName(e.target.value)} className="w-full sm:w-72" />
            </SettingRow>
            {pathField('Folder', 'settings-path', path, setPath, 'path')}
            {manifest && (
              <SettingRow label="Summary" htmlFor="settings-summary" stack>
                <Input id="settings-summary" aria-label="Project summary" value={manifest.project.summary} onChange={(e) => patch('project', { summary: e.target.value })} />
              </SettingRow>
            )}
            {manifest && (
              <SettingRow label="Settings location" htmlFor="settings-storage">
                <Select value={storage} onValueChange={(v) => setStorage(v as ManifestStorage)}>
                  <SelectTrigger id="settings-storage" className="w-full sm:w-72">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="personal">On this computer</SelectItem>
                    <SelectItem value="repository">In the repository</SelectItem>
                  </SelectContent>
                </Select>
              </SettingRow>
            )}
          </SettingsGroup>
          <SettingsGroup title="Remove" className="mt-6">
            <SettingRow label={archivedAt ? 'Archived' : 'Archive'} description={archivedAt ? undefined : 'Hide from the project list'}>
              {archivedAt ? (
                <Button variant="outline" size="sm" onClick={() => void leave(() => api.projects.unarchive(projectId), 'Restored')}>
                  <ArchiveRestore /> Restore
                </Button>
              ) : (
                <Button variant="outline" size="sm" onClick={() => void leave(() => api.projects.archive(projectId), 'Archived')}>
                  <Archive /> Archive
                </Button>
              )}
            </SettingRow>
            <SettingRow label="Delete" description="From the list only; files stay">
              <Button
                variant="destructive"
                size="sm"
                onClick={() => setAskingDelete(true)}
              >
                <Trash2 /> Delete
              </Button>
              <AlertDialog open={askingDelete} onOpenChange={setAskingDelete}>
                <AlertDialogContent>
                  <AlertDialogTitle>Remove this project from the list?</AlertDialogTitle>
                  <AlertDialogDescription>Its files are not touched.</AlertDialogDescription>
                  <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction onClick={() => void leave(() => api.projects.delete(projectId), 'Removed')}>
                      Delete
                    </AlertDialogAction>
                  </AlertDialogFooter>
                </AlertDialogContent>
              </AlertDialog>
            </SettingRow>
          </SettingsGroup>
        </>
      )}

      {open === 'chat-names' && manifest && (
        <SettingsGroup data-testid="project-chat-names">
          <SettingRow label="Name template" stack>
            <ChatNameEditor
              projectId={projectId}
              parts={manifest.chat_name?.parts ?? []}
              onChange={setChatName}
            />
          </SettingRow>
        </SettingsGroup>
      )}

      {open === 'chat-names' && !manifest && (
        <p className="text-sm text-t-tertiary">No project settings file.</p>
      )}

      {ofProviders.some((s) => s.id === open) && (
        <ProjectProvider key={open} provider={open} folder={folder} tab={tab} onTab={onTab} item={item} onItem={onItem} />
      )}
      {open === 'library' && (manifest ? <SharedLibrary projectPath={folder} projectInstructions={<section aria-label="Project instructions" className="min-w-0"><DetailHeader title="Project instructions" meta={<><span className="inline-flex items-center gap-1.5"><StateDot tone="good" />Always active</span><span>Shared by all chats in this project</span></>} actions={<Button size="sm" disabled={!dirty || saving} onClick={() => void save()}><Save className="size-3.5" /><span aria-hidden="true" className="max-sm:hidden">Save</span><span className="sr-only">Save project instructions</span></Button>} /><label className="mt-4 block"><span className="sr-only">Project instructions</span><Textarea id="settings-instructions" className="min-h-[max(24rem,calc(100dvh-22rem))] font-mono text-sm leading-relaxed" value={instructions} onChange={e => setInstructions(e.target.value)} /></label></section>} /> : <p className="text-sm">Loading project settings…</p>)}
      {open === 'task-types' && <><TasksSwitch projectId={projectId} /><TaskTypesSettings projectId={projectId} /></>}
      {open === 'workflows' && <WorkflowsSettings projectId={projectId} projectPath={folder} item={item} onItem={onItem} />}
      {open === 'topics' && <TopicsSettings projectId={projectId} item={item} onItem={onItem} />}
      {open === 'watchers' && <WatcherPresetsSettings projectId={projectId} item={item} onItem={onItem} />}
      {open === 'files' && (
        <div className="flex h-full flex-col">
          <AgentFilesBrowser projectPath={folder} />
        </div>
      )}
    </SettingsScreen>
  );
}
