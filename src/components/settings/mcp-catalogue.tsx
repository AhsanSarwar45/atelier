/**
 * The catalogue an MCP server is found in and added from (bw-6ecp.6).
 *
 * Adding one used to mean knowing the package name and the flags it wants,
 * which is fine for somebody who has read the server's README and no use to
 * somebody who only knows they want Notion. This is the other way in: shelves
 * to browse, a box to search, and Add on every row.
 *
 * Browsing shows the curated set the server bundles — categorised, with an icon
 * and a line about each. Typing searches the official registry live, which is
 * far larger and has neither, and what comes back wears the curated set's icon
 * and shelf wherever the two name the same repository.
 */
'use client';

import { memo, useCallback, useEffect, useMemo, useState } from 'react';

import { Boxes, Plus, Search } from 'lucide-react';

import { CatalogueList } from '@/components/settings/catalogue-list';
import { KindIcon } from '@/components/settings/kind-icon';
import { infoOfEntry, McpPage } from '@/components/settings/mcp-page';
import type { Scope } from '@/components/settings/provider-settings-api';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { useToast } from '@/hooks/use-toast';
import type { Provider, McpCatalogue as Catalogue, McpCatalogueEntry, McpServer, McpSource, SettingsScope } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

/** The same wiring the panel does; spelled here so the two do not import each other. */
function wireScope(scope: Scope): SettingsScope {
  return scope.kind === 'account' ? { scope: 'account', profileId: scope.profileId } : { scope: 'project', projectPath: scope.projectPath, profileId: scope.profileId };
}

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** `devops` is a directory name; the user is shown a shelf. */
export function shelfName(id: string): string {
  const words: Record<string, string> = {
    ai: 'AI',
    devops: 'DevOps',
    iot: 'IoT',
  };
  return words[id] ?? id.charAt(0).toUpperCase() + id.slice(1).replace(/-/g, ' ');
}

/**
 * One row, and the boxes it asks for before it can be added. What was typed
 * lives in the list, not the row: a row scrolled out of view is unmounted, and
 * scrolling back must find the boxes as they were left.
 */
const Row = memo(function Row({
  entry,
  busy,
  form,
  onForm,
  onAdd,
  onOpen,
}: {
  entry: McpCatalogueEntry;
  busy: boolean;
  form: Record<string, string> | undefined;
  onForm: (key: string, form: Record<string, string>) => void;
  onAdd: (entry: McpCatalogueEntry, env: Record<string, string>) => Promise<void>;
  onOpen: (entry: McpCatalogueEntry) => void;
}) {
  const needs = entry.needs ?? [];
  const asking = form !== undefined;
  const given = form ?? {};
  const setAsking = () => onForm(entryKey(entry), {});
  const missing = needs.some((need) => !(given[need.name] ?? '').trim());

  return (
    <div className="flex flex-col gap-2 px-3 py-2 transition-colors hover:bg-surface-overlay/40" data-testid={`catalogue-entry-${entry.id}`}>
      <div className="flex items-start gap-3">
        <KindIcon kind="server" src={entry.icon} />
        <Button
          variant="ghost"
          size="none"
          className="block h-auto min-w-0 flex-1 whitespace-normal text-left font-normal hover:bg-transparent"
          aria-label={`Open ${entry.title}`}
          onClick={() => onOpen(entry)}
          data-testid={`catalogue-open-${entry.id}`}
        >
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-sm font-medium text-t-primary">{entry.title}</span>
            {entry.category && (
              <Badge variant="secondary" size="sm">
                {shelfName(entry.category)}
              </Badge>
            )}
            {entry.container && (
              <Tooltip label="Runs in Docker">
                <Badge variant="outline" size="sm">
                  Needs Docker
                </Badge>
              </Tooltip>
            )}
            {entry.transport === 'http' && (
              <Badge variant="outline" size="sm">
                Remote
              </Badge>
            )}
          </div>
          {entry.description && <p className="line-clamp-1 text-xs text-t-muted">{entry.description}</p>}
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => (needs.length > 0 && !asking ? setAsking() : void onAdd(entry, given))}
          data-testid={`catalogue-add-${entry.id}`}
        >
          {busy ? <Spinner size="inherit" /> : <Plus />} Add
        </Button>
      </div>
      {asking && needs.length > 0 && (
        <div className="space-y-2 pl-11" data-testid={`catalogue-needs-${entry.id}`}>
          <p className="text-xs font-medium text-t-secondary">Required</p>
          {needs.map((need) => (
            <div key={need.name} className="space-y-1">
              <Input
                aria-label={need.name}
                placeholder={need.name}
                value={given[need.name] ?? ''}
                onChange={(e) => onForm(entryKey(entry), { ...given, [need.name]: e.target.value })}
                className="font-mono text-xs"
                data-testid={`catalogue-need-${entry.id}-${need.name}`}
              />
              {need.description && <p className="text-xs text-t-muted">{need.description}</p>}
            </div>
          ))}
          <Button size="sm" disabled={busy || missing} onClick={() => void onAdd(entry, given)} data-testid={`catalogue-confirm-${entry.id}`}>
            {busy && <Spinner size="inherit" />} Add
          </Button>
        </div>
      )}
    </div>
  );
});

/** A catalogue server's page, with the boxes it needs filled in before Add. */
function EntryPage({
  entry,
  busy,
  form,
  onForm,
  onAdd,
  onBack,
}: {
  entry: McpCatalogueEntry;
  busy: boolean;
  form: Record<string, string> | undefined;
  onForm: (key: string, form: Record<string, string>) => void;
  onAdd: (entry: McpCatalogueEntry, env: Record<string, string>) => Promise<void>;
  onBack: () => void;
}) {
  const needs = entry.needs ?? [];
  const given = form ?? {};
  const missing = needs.some((need) => !(given[need.name] ?? '').trim());
  return (
    <McpPage
      info={infoOfEntry(entry)}
      backLabel="All servers"
      onBack={onBack}
      wide={false}
      actions={
        <Button size="sm" disabled={busy || missing} onClick={() => void onAdd(entry, given)} data-testid={`mcp-page-add-${entry.id}`}>
          {busy ? <Spinner size="inherit" /> : <Plus />} Add
        </Button>
      }
    >
      {needs.length > 0 && (
        <div className="space-y-2" data-testid={`mcp-page-needs-${entry.id}`}>
          <p className="text-xs font-medium text-t-secondary">Required</p>
          {needs.map((need) => (
            <div key={need.name} className="space-y-1">
              <Input
                aria-label={need.name}
                placeholder={need.name}
                value={given[need.name] ?? ''}
                onChange={(e) => onForm(entryKey(entry), { ...given, [need.name]: e.target.value })}
                className="font-mono text-xs"
                data-testid={`mcp-page-need-${entry.id}-${need.name}`}
              />
              {need.description && <p className="text-xs text-t-muted">{need.description}</p>}
            </div>
          ))}
        </div>
      )}
    </McpPage>
  );
}

function entryKey(entry: McpCatalogueEntry): string {
  return `${entry.registryName ?? ''}:${entry.id}`;
}

/** What a row is matched by while the registry has not answered yet. */
function locallyMatches(entry: McpCatalogueEntry, want: string): boolean {
  return [entry.id, entry.title, entry.description ?? ''].join(' ').toLowerCase().includes(want);
}

export function McpCatalogue({ provider, scope, source, onAdded }: { provider: Provider; scope: Scope; source: McpSource; onAdded: (servers: McpServer[]) => void }) {
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');
  const [typed, setTyped] = useState('');
  const [shelf, setShelf] = useState<string | null>(null);
  const [catalogue, setCatalogue] = useState<Catalogue | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  // The search the shown catalogue answered; while it differs from `search`, a
  // newer answer is on its way.
  const [answered, setAnswered] = useState<string | null>(null);
  // The boxes each row has opened, by entry, kept while the sheet is open.
  const [forms, setForms] = useState<Record<string, Record<string, string>>>({});
  const onForm = useCallback((key: string, form: Record<string, string>) => setForms((was) => ({ ...was, [key]: form })), []);
  /** The entry whose page is drawn in place of the list. */
  const [viewing, setViewing] = useState<McpCatalogueEntry | null>(null);
  const { toast } = useToast();

  // A keystroke is not a search: the registry is asked once the typing stops.
  useEffect(() => {
    const timer = setTimeout(() => setSearch(typed), 300);
    return () => clearTimeout(timer);
  }, [typed]);

  useEffect(() => {
    if (!open) return;
    let live = true;
    const asked = search.trim();
    setUnread(null);
    // The last answer stays up while the next one is fetched, so the list never
    // blanks out between keystrokes.
    sendCommand<Catalogue>({ type: 'mcp.catalogue', ...(asked ? { search: asked } : {}) })
      .then((r) => {
        if (!live) return;
        setCatalogue(r);
        setAnswered(asked);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
  }, [open, search, attempt]);

  const add = useCallback(
    async (entry: McpCatalogueEntry, env: Record<string, string>) => {
      setBusy(entry.id);
      try {
        const { servers } = await sendCommand<{ servers: McpServer[] }>({
          type: 'mcp.add-from-catalogue',
          provider,
          ...wireScope(scope),
          source,
          entry,
          env,
        });
        onAdded(servers);
        toast({ title: `${entry.title} added` });
        setOpen(false);
        setForms({});
        setViewing(null);
      } catch (e) {
        toast({ title: "Couldn't add", description: said(e), variant: 'destructive' });
      } finally {
        setBusy(null);
      }
    },
    [provider, scope, source, onAdded, toast],
  );

  // A search is across everything. The shelves are put away while one is typed,
  // and a shelf left ticked from before must not quietly narrow what it found.
  const want = typed.trim().toLowerCase();
  const searching = want.length > 0;
  const waiting = catalogue !== null && answered !== typed.trim();
  const shown = useMemo(() => {
    const entries = catalogue?.entries ?? [];
    if (!searching) return shelf ? entries.filter((e) => e.category === shelf) : entries;
    // Until the registry answers, what is already on screen is narrowed to the
    // words typed so far.
    return waiting ? entries.filter((e) => locallyMatches(e, want)) : entries;
  }, [catalogue, shelf, searching, waiting, want]);

  return (
    <>
      <Button variant="outline" size="sm" onClick={() => setOpen(true)} data-testid="mcp-browse">
        <Boxes /> Browse
      </Button>
      <Dialog
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          if (!next) {
            setForms({});
            setViewing(null);
          }
        }}
      >
        <DialogContent shape="sheet" className="sm:max-w-2xl" data-testid="mcp-catalogue">
          <DialogHeader className={viewing ? 'sr-only' : undefined}>
            <DialogTitle>Add server</DialogTitle>
            <DialogDescription className="sr-only">Add an MCP server from the catalogue</DialogDescription>
          </DialogHeader>
          {viewing && <EntryPage entry={viewing} busy={busy === viewing.id} form={forms[entryKey(viewing)]} onForm={onForm} onAdd={add} onBack={() => setViewing(null)} />}
          <div className={viewing ? 'hidden' : 'contents'}>
          <Input
            start={<Search className="text-t-muted" aria-hidden="true" />}
            end={waiting ? <Spinner size="inherit" label="Searching" data-testid="mcp-catalogue-searching" /> : undefined}
            aria-label="Search servers"
            placeholder="Search servers…"
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            data-testid="mcp-catalogue-search"
          />
          {catalogue && !searching && (
            <div className="flex flex-wrap gap-1.5" data-testid="mcp-catalogue-shelves">
              <Button size="sm" variant={shelf === null ? 'secondary' : 'ghost'} onClick={() => setShelf(null)} data-testid="catalogue-shelf-all">
                All {catalogue.entries.length}
              </Button>
              {catalogue.categories.map((c) => (
                <Button key={c.id} size="sm" variant={shelf === c.id ? 'secondary' : 'ghost'} onClick={() => setShelf(c.id)} data-testid={`catalogue-shelf-${c.id}`}>
                  {shelfName(c.id)} {c.count}
                </Button>
              ))}
            </div>
          )}
          {catalogue?.source === 'curated-only' && (
            <Tooltip label={catalogue.unreachable ?? 'The registry could not be reached'}>
              <p className="text-xs text-t-muted" role="status" data-testid="mcp-catalogue-offline">
                Registry offline — bundled list only
              </p>
            </Tooltip>
          )}
          {unread ? (
            <ReadFailed what="Catalogue unavailable" why={unread} onRetry={() => setAttempt((n) => n + 1)} />
          ) : !catalogue ? (
            <p className="flex items-center gap-2 p-3 text-sm text-t-tertiary">
              <Spinner /> Loading…
            </p>
          ) : shown.length === 0 ? (
            <p className="flex items-center gap-2 p-3 text-sm text-t-tertiary" data-testid="mcp-catalogue-none">
              {waiting ? (
                <>
                  <Spinner /> Searching…
                </>
              ) : (
                'No matches'
              )}
            </p>
          ) : (
            <CatalogueList
              items={shown}
              itemKey={entryKey}
              render={(entry) => <Row entry={entry} busy={busy === entry.id} form={forms[entryKey(entry)]} onForm={onForm} onAdd={add} onOpen={setViewing} />}
              testId="mcp-catalogue-list"
            />
          )}
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
