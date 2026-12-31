/** What Sift searches for. */
'use client';

import { useId, useState, type FormEvent } from 'react';

import { ChevronDown, History, ListTree, Pencil, Plus, Search, TextSearch, Tags, Trash2 } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog';
import { EmptyState } from '@/components/ui/empty-state';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { Textarea } from '@/components/ui/textarea';
import { toast } from '@/hooks/use-toast';
import { cn } from '@/lib/utils';
import { api, type Topic } from '@/sift/api';
import { why } from '@/sift/ask';
import { Detail, DetailList } from '@/sift/detail-list';
import { FilterBar } from '@/sift/filters';
import { Loading } from '@/sift/guard';
import { ICON } from '@/sift/icons';
import { useTopics } from '@/sift/live';
import { count, moment, SITE } from '@/sift/words';

/** The name and the notes of a new topic, or of one that is changed. */
function TopicDialog({ topic, onClose }: { topic?: Topic; onClose: () => void }) {
  const { refetch } = useTopics();
  const [name, setName] = useState(topic?.name ?? '');
  const [notes, setNotes] = useState(topic?.notes ?? '');
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const id = useId();
  const save = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setFailed(null);
    try {
      const wanted = { name: name.trim(), notes: notes.trim() };
      await (topic ? api.changeTopic(topic.id, wanted) : api.addTopic(wanted));
      refetch();
      onClose();
    } catch (error) {
      setFailed(why(error));
      setBusy(false);
    }
  };
  return (
    <DialogContent shape="sheet">
      <form onSubmit={(event) => void save(event)} className="flex flex-col gap-4">
        <DialogHeader>
          <DialogTitle>{topic ? 'Edit topic' : 'Add topic'}</DialogTitle>
          <DialogDescription>{topic ? 'New notes change the next searches.' : 'Sift divides it into subjects and searches for each.'}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <label htmlFor={`${id}-name`} className="text-sm font-medium text-t-secondary">
            Name
          </label>
          <Input id={`${id}-name`} value={name} onChange={(event) => setName(event.target.value)} placeholder="Nuclear energy" maxLength={120} required />
        </div>
        <div className="flex flex-col gap-1.5">
          <label htmlFor={`${id}-notes`} className="text-sm font-medium text-t-secondary">
            Notes
          </label>
          <Textarea id={`${id}-notes`} value={notes} onChange={(event) => setNotes(event.target.value)} placeholder="Reactor engineering and policy. No disaster documentaries." rows={3} />
        </div>
        {failed && (
          <p role="alert" className="text-sm text-danger">
            {failed}
          </p>
        )}
        <DialogFooter>
          <Button type="button" variant="outline" onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button type="submit" loading={busy} disabled={!name.trim()}>
            {topic ? 'Save' : 'Add'}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  );
}

export function AddTopic({ quiet = false }: { quiet?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button size="sm" variant={quiet ? 'outline' : 'primary'} className="shrink-0">
          <Plus aria-hidden="true" /> Add topic
        </Button>
      </DialogTrigger>
      {open && <TopicDialog onClose={() => setOpen(false)} />}
    </Dialog>
  );
}

const refused = (title: string) => (error: unknown) => void toast({ title, description: why(error), variant: 'destructive' });

export function Topics() {
  const { data: topics, error, refetch } = useTopics();
  const [busy, setBusy] = useState(false);
  const searching = topics?.some((topic) => topic.searching) ?? false;
  const search = async () => {
    setBusy(true);
    await api.search().then(refetch, refused('Couldn’t start the search.'));
    setBusy(false);
  };
  const draw = () => {
    if (!topics) return error ? <ReadFailed className="m-4 sm:m-6" what="Couldn’t load the topics." why={error.message} onRetry={refetch} /> : <Loading />;
    if (topics.length === 0) {
      return (
        <EmptyState icon={<Tags />} title="No topics yet" description="Sift searches YouTube, Bilibili and RuTube for the topics you add.">
          <AddTopic />
        </EmptyState>
      );
    }
    return (
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 pb-[calc(1rem+var(--mini-player))] pt-4 sm:px-6">
        <div className="mx-auto flex max-w-4xl flex-col gap-3">
          {topics.map((topic) => (
            <TopicCard key={topic.id} topic={topic} onChanged={refetch} />
          ))}
        </div>
      </div>
    );
  };
  return (
    <>
      {topics !== null && topics.length > 0 && (
        <FilterBar className="mx-auto w-full max-w-[59rem]">
          <span className="mr-auto text-sm text-t-tertiary">{count(topics.length, 'topic')}</span>
          <AddTopic quiet />
          <Button variant="outline" size="sm" className="shrink-0" loading={busy || searching} onClick={() => void search()}>
            {!busy && !searching && <Search aria-hidden="true" />}
            {searching ? 'Searching…' : 'Search now'}
          </Button>
        </FilterBar>
      )}
      {draw()}
    </>
  );
}

function TopicCard({ topic, onChanged }: { topic: Topic; onChanged: () => void }) {
  const [editing, setEditing] = useState(false);
  const [open, setOpen] = useState(false);
  // The switch moves at once, and back when the change is refused.
  const [wanted, setWanted] = useState<boolean | null>(null);
  const heading = useId();
  const phrases = topic.subjects.reduce((sum, subject) => sum + subject.phrases.length, 0);
  const enable = async (enabled: boolean) => {
    setWanted(enabled);
    await api.changeTopic(topic.id, { enabled }).then(onChanged, refused('Couldn’t change the topic.'));
    setWanted(null);
  };
  return (
    <Panel asChild inset="md">
      <article data-sift-card="" aria-labelledby={heading} className="flex flex-col gap-3">
        <div className="flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <h2 id={heading} className="break-words text-base font-semibold text-t-primary">
              {topic.name}
            </h2>
            {topic.notes && <p className="mt-0.5 whitespace-pre-line break-words text-sm text-t-secondary">{topic.notes}</p>}
          </div>
          <Switch aria-label="Search this topic" checked={wanted ?? topic.enabled} disabled={wanted !== null} onCheckedChange={(on) => void enable(on)} />
        </div>
        {/* On a phone two columns, so that the icons are below each other. */}
        <DetailList label="Topic details" className="grid grid-cols-2 text-xs text-t-tertiary sm:flex">
          <Detail icon={ICON.scored}>{count(topic.videos.scored ?? 0, 'scored video')}</Detail>
          <Detail icon={ICON.queued}>{(topic.videos.queued ?? 0).toLocaleString('en')} queued</Detail>
          <Detail icon={ListTree}>{count(topic.subjects.length, 'subject')}</Detail>
          <Detail icon={TextSearch}>{count(phrases, 'search phrase')}</Detail>
          {topic.searching ? (
            <li className="col-span-2 flex items-center gap-1.5">
              <Spinner size="2xs" /> Searching…
            </li>
          ) : (
            topic.searched && (
              <Detail icon={History} className="col-span-2">
                Last search {moment(topic.searched)}
              </Detail>
            )
          )}
        </DetailList>
        {topic.error && <p className="text-sm text-danger">{topic.error}</p>}
        <div className="flex flex-wrap items-center gap-2">
          {topic.subjects.length > 0 && (
            <Button variant="outline" size="xs" aria-expanded={open} onClick={() => setOpen(!open)}>
              <ChevronDown aria-hidden="true" className={cn('transition-transform duration-200 motion-reduce:transition-none', open && 'rotate-180')} />
              {open ? 'Hide subjects' : 'Show subjects'}
            </Button>
          )}
          <Dialog open={editing} onOpenChange={setEditing}>
            <DialogTrigger asChild>
              <Button variant="outline" size="xs">
                <Pencil aria-hidden="true" /> Edit
              </Button>
            </DialogTrigger>
            {editing && <TopicDialog topic={topic} onClose={() => setEditing(false)} />}
          </Dialog>
          <DeleteTopic topic={topic} onChanged={onChanged} />
        </div>
        {open && (
          <ul className="grid gap-3 border-t border-border/60 pt-3 sm:grid-cols-2">
            {topic.subjects.map((subject) => (
              <li key={subject.name} className="min-w-0">
                <h3 className="text-sm font-medium text-t-primary">{subject.name}</h3>
                <ul className="mt-1 flex flex-col gap-1">
                  {subject.phrases.map((phrase) => (
                    <li key={`${phrase.site} ${phrase.text}`} className="flex items-baseline gap-2 text-xs text-t-secondary">
                      <Badge size="xs" variant="outline" className="shrink-0">
                        <span>{SITE[phrase.site]}</span>
                      </Badge>
                      <span className="min-w-0 break-words">{phrase.text}</span>
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        )}
      </article>
    </Panel>
  );
}

function DeleteTopic({ topic, onChanged }: { topic: Topic; onChanged: () => void }) {
  return (
    <ConfirmDialog
      trigger={
        <Button variant="outline" size="xs">
          <Trash2 aria-hidden="true" /> Delete
        </Button>
      }
      title={`Delete “${topic.name}”?`}
      description="Its queued videos are deleted. Scored videos stay in All videos."
      action="Delete"
      onConfirm={() => void api.deleteTopic(topic.id).then(onChanged, refused('Couldn’t delete the topic.'))}
    />
  );
}
