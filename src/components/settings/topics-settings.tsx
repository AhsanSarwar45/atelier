/**
 * Project settings > Topics: the project's ledger topics, listed with how
 * many entries and chats each has, and one of them open (`item=<slug>`, or
 * `new` for a draft) to rename it, merge it into another, delete it, or read
 * its ledger (docs/designs/ledgers-and-watchers.md).
 *
 * A topic is a lasting area of the project, such as "Path tracer"; agents
 * attach their chats to one and record what they tried in its ledger.
 */
'use client';

import { useCallback, useEffect, useMemo, useState } from 'react';

import { useRouter } from 'next/navigation';

import { ArrowLeft, BookMarked, GitMerge, Plus, Save, Trash2 } from 'lucide-react';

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
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { addressWith } from '@/lib/address';
import { request } from '@/lib/api';
import { LedgerEntries, type LedgerEntry } from '@/workbench/ledger-view';

import { useOpenItem } from './item-page';
import { DetailHeader, Label, ListEmpty, ListGroup, ListHeader, ListRow, MoreMenu } from './library-list';
import { SettingRow, SettingsGroup } from './section';
import { confirmLeave, useUnsavedChanges } from './unsaved-changes';
import { slugOf } from './workflows-settings';

export interface LedgerTopic {
  slug: string;
  name: string;
  summary: string;
  entries: number;
  chats: number;
}

export const NEW_TOPIC = 'new';

async function ask<T>(body: Record<string, unknown>): Promise<T> {
  const response = await request('/api/workbench/ledger', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ actor: 'owner', ...body }),
  });
  const answer = (await response.json().catch(() => ({}))) as T & { error?: string };
  if (!response.ok) throw new Error(answer.error ?? `Request failed with status ${response.status}`);
  return answer;
}

const counted = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function TopicsSettings({ projectId, item, onItem }: {
  projectId: string;
  item?: string | null;
  onItem?: (item: string | null) => void;
}) {
  const [open, setOpen] = useOpenItem(item, onItem);
  const [topics, setTopics] = useState<LedgerTopic[]>();
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');

  const load = useCallback(async () => {
    setError('');
    try {
      const answer = await ask<{ topics: LedgerTopic[] }>({ action: 'topic.list', project: projectId });
      setTopics(answer.topics ?? []);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [projectId]);
  useEffect(() => {
    void load();
  }, [load]);

  const shown = useMemo(() => {
    const words = query.trim().toLowerCase();
    return (topics ?? []).filter((t) => !words || `${t.name} ${t.slug} ${t.summary}`.toLowerCase().includes(words));
  }, [topics, query]);

  let body;
  if (error && !topics) {
    body = <ReadFailed what="Couldn't load topics" why={error} onRetry={() => void load()} />;
  } else if (!topics) {
    body = <div className="flex justify-center py-12"><Spinner /></div>;
  } else if (open && (open === NEW_TOPIC || topics.some((t) => t.slug === open))) {
    body = (
      <TopicPage
        key={open}
        projectId={projectId}
        topic={open === NEW_TOPIC ? null : topics.find((t) => t.slug === open)!}
        topics={topics}
        onChanged={async (slug) => {
          await load();
          setOpen(slug);
        }}
        onBack={() => setOpen(null)}
      />
    );
  } else {
    body = (
      <>
        <ListHeader query={query} onQuery={setQuery} placeholder="Search topics">
          <Button size="sm" onClick={() => setOpen(NEW_TOPIC)}>
            <Plus className="size-3.5" />
            <Label>New topic</Label>
          </Button>
        </ListHeader>
        {topics.length === 0 ? (
          <ListEmpty>No topics yet. A topic is a lasting area of the project, such as Path tracer or Physics engine.</ListEmpty>
        ) : shown.length === 0 ? (
          <ListEmpty>No results</ListEmpty>
        ) : (
          <ListGroup>
            {shown.map((topic) => (
              <ListRow
                key={topic.slug}
                testId={`topic-row-${topic.slug}`}
                title={topic.name}
                subtitle={`${counted(topic.entries, 'entry', 'entries')} · ${counted(topic.chats, 'chat', 'chats')}`}
                icon={<BookMarked />}
                tone="quiet"
                stateLabel=""
                selected={false}
                onSelect={() => setOpen(topic.slug)}
              />
            ))}
          </ListGroup>
        )}
      </>
    );
  }

  return <div data-testid="topics-settings" className="mx-auto w-full min-w-0 max-w-3xl">{body}</div>;
}

function TopicPage({ projectId, topic, topics, onChanged, onBack }: {
  projectId: string;
  topic: LedgerTopic | null;
  topics: LedgerTopic[];
  onChanged: (slug: string | null) => Promise<void>;
  onBack: () => void;
}) {
  const router = useRouter();
  const start = { name: topic?.name ?? '', slug: topic?.slug ?? '', summary: topic?.summary ?? '' };
  const [draft, setDraft] = useState(start);
  // A new topic's ID follows its name until it is typed manually.
  const [slugTyped, setSlugTyped] = useState(!!topic);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [asking, setAsking] = useState<'delete' | 'merge' | null>(null);
  const [into, setInto] = useState('');
  const [entries, setEntries] = useState<LedgerEntry[]>();
  const dirty = JSON.stringify(draft) !== JSON.stringify(start);
  const forget = useUnsavedChanges(dirty, () => setDraft(start));
  const others = topics.filter((t) => t.slug !== topic?.slug);

  useEffect(() => {
    if (!topic) return;
    ask<{ entries: LedgerEntry[] }>({ action: 'list', project: projectId, topic: topic.slug })
      .then((answer) => setEntries(answer.entries ?? []))
      .catch((e) => setError(e instanceof Error ? e.message : String(e)));
  }, [projectId, topic]);

  const edit = (change: Partial<typeof draft>) => {
    setError('');
    setDraft((d) => {
      const next = { ...d, ...change };
      if (!slugTyped && change.name !== undefined) next.slug = slugOf(change.name, topics.map((t) => t.slug), 'topic').slice(0, 40);
      return next;
    });
  };

  async function run(work: () => Promise<string | null>) {
    setSaving(true);
    setError('');
    try {
      const next = await work();
      forget();
      await onChanged(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  function save() {
    if (!draft.name.trim()) return setError('Name is required');
    if (!draft.slug.trim()) return setError('ID is required');
    const fields = { name: draft.name.trim(), summary: draft.summary.trim() };
    void run(async () => {
      if (topic) await ask({ action: 'topic.update', project: projectId, topic: topic.slug, slug: draft.slug.trim(), ...fields });
      else await ask({ action: 'topic.create', project: projectId, slug: draft.slug.trim(), ...fields });
      return draft.slug.trim();
    });
  }

  function openChat(chat: string) {
    const search = typeof window === 'undefined' ? '' : window.location.search;
    confirmLeave(() => router.push(addressWith(new URLSearchParams(search), { tab: 'chat', chat, message: null, settings: null, ptab: null, pitem: null, find: null })));
  }

  const mergeName = others.find((t) => t.slug === into)?.name ?? '';

  return (
    <div className="min-w-0">
      <Button variant="ghost" size="sm" className="-ml-2 mb-2" onClick={() => confirmLeave(onBack)} data-testid="back-to-list">
        <ArrowLeft className="size-4" />
        Topics
      </Button>
      <DetailHeader
        title={draft.name.trim() || 'New topic'}
        meta={topic && <span>{counted(topic.entries, 'entry', 'entries')} · {counted(topic.chats, 'chat', 'chats')}</span>}
        actions={
          <>
            <Button size="sm" disabled={saving || !dirty} onClick={save}>
              <Save className="size-3.5" />
              {topic ? 'Save' : 'Create'}
            </Button>
            {topic && (
              <MoreMenu disabled={saving}>
                <DropdownMenuItem disabled={others.length === 0} onSelect={() => { setInto(''); setAsking('merge'); }}>
                  <GitMerge />
                  Merge into…
                </DropdownMenuItem>
                <DropdownMenuItem variant="destructive" onSelect={() => setAsking('delete')}>
                  <Trash2 />
                  Delete
                </DropdownMenuItem>
              </MoreMenu>
            )}
          </>
        }
      />
      {error && <Panel tone="danger" role="alert" className="mt-4 text-sm text-danger">{error}</Panel>}

      <SettingsGroup title="General" className="mt-6">
        <SettingRow label="Name" htmlFor="topic-name">
          <Input id="topic-name" value={draft.name} placeholder="Path tracer" onChange={(e) => edit({ name: e.target.value })} className="w-full sm:w-72" />
        </SettingRow>
        <SettingRow label="ID" description="Agents use this ID to attach to the topic" htmlFor="topic-slug">
          <Input
            id="topic-slug"
            value={draft.slug}
            placeholder="path-tracer"
            onChange={(e) => { setSlugTyped(true); edit({ slug: e.target.value.toLowerCase() }); }}
            className="w-full font-mono sm:w-72"
          />
        </SettingRow>
        <SettingRow label="Description" description="What belongs in this topic; agents read it to pick one" htmlFor="topic-summary" stack>
          <Textarea
            id="topic-summary"
            value={draft.summary}
            placeholder="Rendering: sampling, BVH, denoising, GPU kernels"
            onChange={(e) => edit({ summary: e.target.value })}
            className="min-h-20 text-sm"
          />
        </SettingRow>
      </SettingsGroup>

      {topic && (
        <section aria-label="Ledger" className="mb-8 flex min-w-0 flex-col gap-3">
          <h2 className="text-base font-semibold text-t-primary">Ledger</h2>
          {entries ? <LedgerEntries entries={entries} onOpenChat={openChat} /> : <div className="flex justify-center py-6"><Spinner /></div>}
        </section>
      )}

      <AlertDialog open={asking === 'delete'} onOpenChange={(next) => !next && setAsking(null)}>
        <AlertDialogContent>
          <AlertDialogTitle>Delete this topic?</AlertDialogTitle>
          <AlertDialogDescription>
            {topic?.name} and its {counted(topic?.entries ?? 0, 'entry', 'entries')} will be deleted, and chats will no longer be attached to it. This can&apos;t be undone.
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => void run(async () => {
                await ask({ action: 'topic.delete', project: projectId, topic: topic!.slug });
                return null;
              })}
            >
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog open={asking === 'merge'} onOpenChange={(next) => !next && setAsking(null)}>
        <AlertDialogContent>
          <AlertDialogTitle>Merge {topic?.name} into another topic</AlertDialogTitle>
          <AlertDialogDescription>
            Its entries move to the end of the topic you pick, and its chats are attached there instead. {topic?.name} is then removed.
          </AlertDialogDescription>
          <Select value={into} onValueChange={setInto}>
            <SelectTrigger aria-label="Merge into" className="w-full">
              <SelectValue placeholder="Choose a topic" />
            </SelectTrigger>
            <SelectContent>
              {others.map((t) => (
                <SelectItem key={t.slug} value={t.slug}>{t.name}</SelectItem>
              ))}
            </SelectContent>
          </Select>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={!into}
              onClick={() => void run(async () => {
                await ask({ action: 'topic.merge', project: projectId, topic: topic!.slug, into });
                return into;
              })}
            >
              {mergeName ? `Merge into ${mergeName}` : 'Merge'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
