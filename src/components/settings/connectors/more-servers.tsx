/** What the list of MCP servers has for a search, below the services Atelier knows itself. */
'use client';

import { useEffect, useMemo, useState } from 'react';

import { Card } from '@/components/settings/connectors/choice-card';
import { draftOf, type CustomDraft } from '@/components/settings/connectors/custom-form';
import { ConnectorIcon } from '@/components/settings/connectors/parts';
import { serviceOf } from '@/components/settings/connectors/pasted';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import type { ConnectorService, CustomServer } from '@/workbench/connectors';
import type { McpCatalogue, McpCatalogueEntry } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

/** One letter matches most of the list. */
const SEARCHED_FROM = 2;
const TYPING_STOPS_MS = 300;
const SHOWN = 10;

interface Answer {
  search: string;
  catalogue?: McpCatalogue;
  error?: string;
}

function serverOfEntry({ title, url, command, args, env }: McpCatalogueEntry): CustomServer {
  return { name: title, url, command, args, env };
}

/** The registry gives a name to the GitHub account or the domain it starts with, and to nobody else. */
function publisherOf(registryName?: string): string | undefined {
  return registryName?.split('/')[0].replace(/^io\.github\./, '');
}

export function MoreServers({ wanted, services, onChoose }: { wanted: string; services: ConnectorService[]; onChoose: (server: CustomDraft) => void }) {
  const search = wanted.length >= SEARCHED_FROM ? wanted : '';
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [all, setAll] = useState(false);

  useEffect(() => {
    setAll(false);
    if (!search) {
      setAnswer(null);
      return;
    }
    let live = true;
    // A keystroke is not a search: it is asked once the typing stops.
    const timer = setTimeout(() => {
      sendCommand<McpCatalogue>({ type: 'mcp.catalogue', search })
        .then((catalogue) => live && setAnswer({ search, catalogue }))
        .catch((error: Error) => live && setAnswer({ search, error: error.message }));
    }, TYPING_STOPS_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [search, attempt]);

  // A server of a service in the list above is offered there.
  const entries = useMemo(() => (answer?.catalogue?.entries ?? []).filter((entry) => !serviceOf(serverOfEntry(entry), services)), [answer, services]);

  if (!search) return null;
  const waiting = answer?.search !== search;
  // The last answer stays up until the next one is there.
  const shown = all ? entries : entries.slice(0, SHOWN);
  const offline = answer?.catalogue?.source === 'curated-only';

  return (
    <section className="space-y-2" aria-busy={waiting} data-testid="connector-more">
      <h3 className="flex min-h-6 items-center gap-2 text-sm font-medium text-t-tertiary">
        More MCP servers
        {waiting && <Spinner size="xs" label="Searching" />}
        {offline && (
          <Tooltip label={answer.catalogue?.unreachable}>
            <span className="text-xs font-normal text-t-muted">Offline</span>
          </Tooltip>
        )}
      </h3>
      {answer?.error !== undefined && !waiting ? (
        <div className="flex flex-wrap items-center gap-3">
          <p role="alert" className="min-w-0 text-sm text-danger">
            Couldn’t search. {answer.error}
          </p>
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              setAnswer(null);
              setAttempt((n) => n + 1);
            }}
          >
            Try again
          </Button>
        </div>
      ) : shown.length > 0 ? (
        <>
          <ul className="grid gap-2 sm:grid-cols-2">
            {shown.map((entry) => (
              <li key={`${entry.registryName ?? ''}:${entry.id}`} className="min-w-0">
                <Card
                  icon={<ConnectorIcon icon={entry.icon ?? null} />}
                  name={entry.title}
                  by={publisherOf(entry.registryName)}
                  description={entry.description}
                  onClick={() => onChoose(draftOf(serverOfEntry(entry), entry.needs))}
                  testId={`connector-more-${entry.id}`}
                />
              </li>
            ))}
          </ul>
          {entries.length > SHOWN && (
            <Button variant="ghost" size="sm" onClick={() => setAll((now) => !now)}>
              {all ? 'Show fewer' : `Show all ${entries.length}`}
            </Button>
          )}
        </>
      ) : (
        !waiting && <p className="text-sm text-t-muted">No matches</p>
      )}
    </section>
  );
}
