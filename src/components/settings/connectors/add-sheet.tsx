/**
 * Add connector: one box that searches the services and recognises a pasted
 * server, then the sheet that connects what was chosen.
 */
'use client';

import { useMemo, useState } from 'react';

import { ChevronLeft, ClipboardPaste, Search, SquareTerminal } from 'lucide-react';

import { Card, Tile } from '@/components/settings/connectors/choice-card';
import { ConnectForm, type Subject } from '@/components/settings/connectors/connect-sheet';
import { NO_SERVER, draftOf } from '@/components/settings/connectors/custom-form';
import { MoreServers } from '@/components/settings/connectors/more-servers';
import { ConnectorIcon } from '@/components/settings/connectors/parts';
import { joinCommand, readPasted, serviceOf } from '@/components/settings/connectors/pasted';
import type { AddScope } from '@/components/settings/connectors/reach';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';
import type { ConnectorList, ConnectorService, CustomServer } from '@/workbench/connectors';

/** The sheet, and what opens it. `add` with a service goes straight to connecting that one: "Connect another". */
export function useAddConnector(list: ConnectorList | null, scope: AddScope, onOpen: (id: string) => void) {
  const [adding, setAdding] = useState<{ open: boolean; times: number; service?: ConnectorService }>({ open: false, times: 0 });
  const add = (service?: ConnectorService) => setAdding(({ times }) => ({ open: true, times: times + 1, service }));
  const close = () => setAdding((was) => ({ ...was, open: false }));
  const sheet = list && adding.times > 0 && (
    // Each time starts from nothing.
    <AddSheet
      key={adding.times}
      open={adding.open}
      service={adding.service}
      list={list}
      scope={scope}
      onOpen={(id) => {
        close();
        onOpen(id);
      }}
      onClose={close}
    />
  );
  return { add, sheet };
}

function AddSheet({
  open,
  service,
  list,
  scope,
  onOpen,
  onClose,
}: {
  open: boolean;
  service?: ConnectorService;
  list: ConnectorList;
  scope: AddScope;
  /** Opens the sheet of a connector that is there already. */
  onOpen: (id: string) => void;
  onClose: () => void;
}) {
  const [subject, setSubject] = useState<Subject | null>(service ? { service } : null);
  const [text, setText] = useState('');
  const title = !subject ? 'Add connector' : 'service' in subject ? `Connect ${subject.service.name}` : 'Custom MCP server';

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent shape="sheet" className={cn('content-start', subject ? 'sm:max-w-lg' : 'sm:max-w-2xl')} data-testid="connector-add">
        <DialogHeader className="pr-6">
          <div className="flex items-center gap-2">
            {subject && !service && (
              <Button variant="ghost" mode="icon" size="sm" className="-ml-2" aria-label="All connectors" onClick={() => setSubject(null)} data-testid="connector-add-back">
                <ChevronLeft />
              </Button>
            )}
            {subject && ('service' in subject ? <ConnectorIcon icon={subject.service.icon} /> : <Tile icon={SquareTerminal} />)}
            <DialogTitle className="min-w-0 truncate py-1">{title}</DialogTitle>
          </div>
          <DialogDescription className="sr-only">{title}</DialogDescription>
        </DialogHeader>
        {subject ? (
          <ConnectForm subject={subject} list={list} scope={scope} onClose={onClose} />
        ) : (
          <Choose list={list} text={text} onText={setText} onChoose={setSubject} onOpen={onOpen} />
        )}
      </DialogContent>
    </Dialog>
  );
}

function Choose({ list, text, onText, onChoose, onOpen }: { list: ConnectorList; text: string; onText: (text: string) => void; onChoose: (subject: Subject) => void; onOpen: (id: string) => void }) {
  const pasted = useMemo(() => readPasted(text), [text]);
  const wanted = text.trim().toLowerCase();
  const services = useMemo(() => found(list.services, wanted), [list.services, wanted]);
  // Atelier's own that no service stands for.
  const builtIn = found(
    list.connectors.filter((c) => c.builtIn && !list.services.some((s) => s.id === c.service)).map((c) => ({ ...c, description: 'Runs on this computer', words: [] })),
    wanted,
  );

  return (
    <div className="min-w-0 space-y-4">
      <Input
        autoFocus
        start={<Search aria-hidden="true" />}
        value={text}
        onChange={(e) => onText(e.target.value)}
        placeholder="Search, or paste an address, command or JSON"
        aria-label="Search, or paste an address, command or JSON"
        autoComplete="off"
        spellCheck={false}
        data-testid="connector-search"
      />
      {pasted.length > 0 ? (
        <Pasted servers={pasted} services={list.services} onChoose={onChoose} />
      ) : (
        <>
          <Card icon={<Tile icon={SquareTerminal} />} name="Custom MCP server" onClick={() => onChoose({ custom: NO_SERVER })} testId="connector-custom" />
          {(services.length > 0 || builtIn.length > 0) && (
            <ul className="grid gap-2 sm:grid-cols-2" data-testid="connector-services">
              {services.map((service) => {
                const own = list.connectors.filter((c) => c.service === service.id);
                const atelier = own.find((c) => c.builtIn);
                return (
                  <li key={service.id} className="min-w-0">
                    <Card
                      icon={<ConnectorIcon icon={service.icon} />}
                      name={service.name}
                      description={service.description}
                      mark={atelier ? 'builtIn' : own.length > 0 ? 'connected' : undefined}
                      onClick={() => (atelier ? onOpen(atelier.id) : onChoose({ service }))}
                      testId={`connector-service-${service.id}`}
                    />
                  </li>
                );
              })}
              {builtIn.map((connector) => (
                <li key={connector.id} className="min-w-0">
                  <Card icon={<ConnectorIcon icon={connector.icon} />} name={connector.name} description={connector.description} mark="builtIn" onClick={() => onOpen(connector.id)} testId={`connector-service-${connector.id}`} />
                </li>
              ))}
            </ul>
          )}
          <MoreServers wanted={wanted} services={list.services} onChoose={(custom) => onChoose({ custom })} />
        </>
      )}
    </div>
  );
}

/** The ones that match every word, those whose name begins with what was typed first. */
function found<T extends Pick<ConnectorService, 'name' | 'description' | 'words'>>(all: T[], wanted: string): T[] {
  if (!wanted) return all;
  const parts = wanted.split(/\s+/);
  const matches = all.filter(({ name, description, words }) => {
    const said = [name, description, ...words].join(' ').toLowerCase();
    return parts.every((part) => said.includes(part));
  });
  const first = (one: T) => (one.name.toLowerCase().startsWith(wanted) ? 0 : 1);
  return matches.sort((a, b) => first(a) - first(b));
}

/** A row for each server that was pasted, with the service it is the server of before it. */
function Pasted({ servers, services, onChoose }: { servers: CustomServer[]; services: ConnectorService[]; onChoose: (subject: Subject) => void }) {
  return (
    <ul className="space-y-2" data-testid="connector-pasted">
      {servers.map((server, i) => {
        const service = serviceOf(server, services);
        return (
          <li key={i} className="space-y-2">
            {service && (
              <Card icon={<ConnectorIcon icon={service.icon} />} name={`Connect ${service.name}`} description={service.description} onClick={() => onChoose({ service })} testId={`connector-service-${service.id}`} />
            )}
            <Card
              icon={<Tile icon={ClipboardPaste} />}
              name={`Add ${server.name}`}
              description={server.url ?? joinCommand([server.command ?? '', ...(server.args ?? [])])}
              onClick={() => onChoose({ custom: draftOf(server) })}
              testId={`connector-pasted-${i}`}
            />
          </li>
        );
      })}
    </ul>
  );
}
