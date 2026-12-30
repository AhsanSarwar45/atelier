/**
 * A project's settings: the same screen as Settings, over the project, with
 * the page in the address (`&settings=<id>`) and its tab in `&ptab=`. The
 * pages are listed in settings-map.ts.
 *
 * Each provider's page is that provider's panels pointed at the project's own
 * files rather than an account's; the Files tab of Agent guidance is the agent
 * files browser scoped to this project (bw-2t1c.10).
 */
'use client';

import { useCallback, useEffect, useMemo, useState } from 'react';

import { useRouter } from 'next/navigation';

import { Archive, ArchiveRestore, FolderSearch, Save, Trash2 } from 'lucide-react';

import { AgentFilesBrowser } from '@/components/agent-files-browser';
import { FolderBrowser } from '@/components/folder-browser';
import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { ChatNameEditor } from '@/components/settings/chat-name-editor';
import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { DetailHeader, StateDot } from '@/components/settings/library-list';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { PageTabs } from '@/components/settings/page-tabs';
import { useProviderSchema, useProviderSchemas } from '@/components/settings/provider-schema';
import { SchemaState, providerSections, providerTabs } from '@/components/settings/provider-section';
import type { Scope } from '@/components/settings/provider-settings-api';
import { ProviderSettingsPanel } from '@/components/settings/provider-settings-panel';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { openTab, projectPages, type SettingsHit } from '@/components/settings/settings-map';
import { relatedLinks } from '@/components/settings/settings-related';
import { SettingsScreen } from '@/components/settings/settings-screen';
import { SharedLibrary, type Category } from '@/components/settings/shared-library';
import { TaskTypesSettings } from '@/components/settings/task-types-settings';
import { TasksSwitch } from '@/components/settings/tasks-switch';
import { TopicsSettings } from '@/components/settings/topics-settings';
import { useUnsavedChanges } from '@/components/settings/unsaved-changes';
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
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { useToast } from '@/hooks/use-toast';
import * as api from '@/lib/api';
import type { ChatNamePart, ManifestStorage, ProjectManifest } from '@/lib/api';
import { updateProject } from '@/lib/db';
import { readNewChatDefaults } from '@/workbench/new-chat-defaults';
import type { Provider } from '@/workbench/protocol';
import { providerInfo, useProvider, useProviderList, useProviderName } from '@/workbench/providers';

export interface ProjectSettingsScreenProps {
  projectId: string;
  projectName: string;
  projectPath: string;
  projectLocalPath?: string;
  archivedAt?: string;
  /** The open page, or null for the menu on a phone and the first page on a desk. */
  section: string | null;
  /** The open tab of that page. */
  tab: string | null;
  /** The setting to scroll to on that page. */
  find?: string | null;
  onOpen: (section: string | null) => void;
  /** Opens the place of a search result. */
  onHit: (hit: SettingsHit) => void;
  /** Opens a tab, and on it the page of one item, when one is named. */
  onTab: (tab: string, item?: string) => void;
  /** The item, such as a plugin or a workflow, whose page is open. */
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
  const known = openTab({ id: provider, label: name, group: '', tabs }, tab);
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
      <PageTabs kind="provider" name={provider} tab={known} onOpen={(t) => onTab(t)} tabs={tabs}>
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
      </PageTabs>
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
  tab: tabInAddress,
  find = null,
  onOpen,
  onHit,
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
  const [saved, setSaved] = useState<ProjectManifest | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [storage, setStorage] = useState<ManifestStorage>('personal');
  const [storedAs, setStoredAs] = useState<ManifestStorage>('personal');
  const { providers, read } = useProviderList();
  const schemas = useProviderSchemas(providers);
  const ofProviders = useMemo(() => providerSections(providers, schemas, 'project'), [providers, schemas]);
  const pages = useMemo(() => projectPages(ofProviders), [ofProviders]);
  const folder = projectLocalPath || projectPath;

  useEffect(() => {
    setName(projectName);
    setPath(projectPath);
  }, [projectName, projectPath]);
  // Not read again when the name or folder changes: that would replace text
  // the user has typed since.
  useEffect(() => {
    let live = true;
    setUnread(null);
    api.projects
      .settings(projectId)
      .then((answer) => {
        if (!live) return;
        setManifest(answer.manifest);
        setSaved(answer.manifest);
        setInstructions(answer.instructions || '');
        setSavedInstructions(answer.instructions || '');
        setStorage(answer.storage);
        setStoredAs(answer.storage);
      })
      .catch((e: unknown) => live && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [projectId, attempt]);

  // The General page and the instructions are each saved on their own page, so
  // saving one sends the other as it was last saved.
  const generalDirty =
    name.trim() !== projectName ||
    path.trim() !== projectPath ||
    storage !== storedAs ||
    JSON.stringify(manifest) !== JSON.stringify(saved);
  useUnsavedChanges(generalDirty, () => {
    setName(projectName);
    setPath(projectPath);
    setStorage(storedAs);
    setManifest(saved);
  });
  const instructionsDirty = instructions !== savedInstructions;
  useUnsavedChanges(instructionsDirty, () => setInstructions(savedInstructions), { ofPage: true });

  const runSave = useCallback(
    async (work: () => Promise<void>) => {
      setSaving(true);
      try {
        await work();
        toast({ title: 'Saved' });
      } catch (err) {
        toast({ title: 'Couldn’t save the settings.', description: err instanceof Error ? err.message : String(err), variant: 'destructive' });
      } finally {
        setSaving(false);
      }
    },
    [toast],
  );

  const saveGeneral = () => {
    const trimmedName = name.trim();
    const trimmedPath = path.trim().replace(/\\/g, '/');
    if (!trimmedName) {
      toast({ title: 'Enter a project name', variant: 'destructive' });
      return;
    }
    void runSave(async () => {
      if (manifest) {
        const updated = { ...manifest, project: { ...manifest.project, display_name: trimmedName } };
        const answer = await api.projects.updateSettings(projectId, updated, savedInstructions);
        if (answer.storage !== storage) await api.projects.moveSettings(projectId, storage);
        setManifest(updated);
        setSaved(updated);
        setStoredAs(storage);
      }
      await updateProject({
        id: projectId,
        ...(trimmedName !== projectName && { name: trimmedName }),
        ...(trimmedPath !== projectPath && { path: trimmedPath }),
      });
      onUpdated();
    });
  };

  const saveInstructions = () =>
    void runSave(async () => {
      if (!saved) return;
      const answer = await api.projects.updateSettings(projectId, saved, instructions);
      setInstructions(answer.instructions || '');
      setSavedInstructions(answer.instructions || '');
    });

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

  const page = pages.find((p) => p.id === (section ?? pages[0].id));
  const open = page?.id;
  const provider = ofProviders.some((p) => p.id === open) ? open : undefined;
  const tab = openTab(page, tabInAddress);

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

  const unreadSettings = unread && (
    <ReadFailed className="mb-8" what="Couldn’t load the project settings." why={unread} onRetry={() => setAttempt((n) => n + 1)} />
  );
  const saveButton = (
    <Button size="sm" className="ml-auto" disabled={!generalDirty || saving} onClick={saveGeneral} data-testid="project-settings-save">
      {saving && <Spinner />} Save
    </Button>
  );

  return (
    <SettingsScreen
      title={projectName}
      backHref={backHref}
      backSteps={backSteps}
      sections={pages}
      section={section}
      tab={tab}
      find={find}
      waiting={Boolean(section) && !page && read !== 'ready'}
      onOpen={onOpen}
      onHit={onHit}
      wide={open === 'library'}
      bar={open === 'project' && (generalDirty || saving) ? saveButton : null}
      related={page ? relatedLinks({ scope: 'project', page: page.id, tab, project: projectId, provider: providerInfo(providers, provider) }) : []}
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
          {unreadSettings}
          {manifest && (
            <SettingsGroup title="Chat names" data-testid="project-chat-names">
              <SettingRow label="Name template" stack>
                <ChatNameEditor projectId={projectId} parts={manifest.chat_name?.parts ?? []} onChange={setChatName} />
              </SettingRow>
            </SettingsGroup>
          )}
          <SettingsGroup title="Remove">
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
                  <AlertDialogTitle>Delete this project from the list?</AlertDialogTitle>
                  <AlertDialogDescription>Its files stay on this computer.</AlertDialogDescription>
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

      {provider && <ProjectProvider key={provider} provider={provider} folder={folder} tab={tabInAddress} onTab={onTab} item={item} onItem={onItem} />}
      {open === 'library' &&
        (manifest ? (
          <SharedLibrary
            projectPath={folder}
            category={tab as Category}
            onCategory={(next) => onTab(next)}
            files={
              <div className="flex h-full flex-col">
                <AgentFilesBrowser projectPath={folder} />
              </div>
            }
            projectInstructions={
              <section aria-label="Project instructions" className="min-w-0">
                <DetailHeader
                  title="Project instructions"
                  meta={
                    <>
                      <span className="inline-flex items-center gap-1.5">
                        <StateDot tone="good" />
                        Always active
                      </span>
                      <span>Shared by all chats in this project</span>
                    </>
                  }
                  actions={
                    <Button size="sm" disabled={!instructionsDirty || saving} onClick={saveInstructions}>
                      <Save className="size-3.5" />
                      <span aria-hidden="true" className="max-sm:hidden">
                        Save
                      </span>
                      <span className="sr-only">Save project instructions</span>
                    </Button>
                  }
                />
                <label className="mt-4 block">
                  <span className="sr-only">Project instructions</span>
                  <Textarea
                    id="settings-instructions"
                    className="min-h-[max(24rem,calc(100dvh-22rem))] font-mono text-sm leading-relaxed"
                    value={instructions}
                    onChange={(e) => setInstructions(e.target.value)}
                  />
                </label>
              </section>
            }
          />
        ) : (
          unreadSettings || <p className="text-sm text-t-tertiary">Loading…</p>
        ))}
      {open === 'task-types' && (
        <PageTabs name="task-types" tab={tab} onOpen={(t) => onTab(t)} tabs={page?.tabs ?? []}>
          {tab === 'types' ? <TaskTypesSettings projectId={projectId} /> : <TasksSwitch projectId={projectId} />}
        </PageTabs>
      )}
      {open === 'watchers' && <WatcherPresetsSettings projectId={projectId} item={item} onItem={onItem} />}
      {open === 'workflows' && <WorkflowsSettings projectId={projectId} projectPath={folder} item={item} onItem={onItem} />}
      {open === 'topics' && <TopicsSettings projectId={projectId} item={item} onItem={onItem} />}
    </SettingsScreen>
  );
}
