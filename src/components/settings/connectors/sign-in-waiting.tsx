/** What a sheet shows while a service's own page is signed in to. */
'use client';

import { useId, useState } from 'react';

import { ExternalLink } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { DialogFooter } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { sendCommand } from '@/workbench/use-session';

/** The page the sign-in ends on is on Atelier's computer. A browser elsewhere cannot open it. */
function onThisComputer(): boolean {
  return ['localhost', '127.0.0.1', '[::1]'].includes(window.location.hostname);
}

export function SignInWaiting({ id, url, onCancel }: { id: string; url: string; onCancel: () => void }) {
  const [elsewhere, setElsewhere] = useState(() => !onThisComputer());
  return (
    <div className="space-y-4" data-testid="connector-waiting">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p role="status" className="flex items-center gap-2 text-sm text-t-secondary">
          <Spinner size="sm" />
          Waiting for sign-in
        </p>
        <Button asChild variant="outline" size="sm">
          <a href={url} target="_blank" rel="noreferrer" data-testid="connector-sign-in-page">
            <ExternalLink /> Open sign-in page
          </a>
        </Button>
      </div>
      <Collapsible open={elsewhere} onOpenChange={setElsewhere}>
        <CollapsibleTriggerRow size="sm">Signed in on another device?</CollapsibleTriggerRow>
        <CollapsibleContent>
          <PasteAddress id={id} />
        </CollapsibleContent>
      </Collapsible>
      <DialogFooter>
        <Button type="button" variant="outline" onClick={onCancel}>
          Cancel
        </Button>
      </DialogFooter>
    </div>
  );
}

/** The address the browser ended on carries what the sign-in answered. */
function PasteAddress({ id }: { id: string }) {
  const field = useId();
  const [address, setAddress] = useState('');
  const [sending, setSending] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);

  const send = async () => {
    if (sending || !address.trim()) return;
    setSending(true);
    setRefused(null);
    try {
      await sendCommand({ type: 'connectors.sign-in.paste', id, address: address.trim() });
    } catch (error) {
      setRefused((error as Error).message);
    } finally {
      setSending(false);
    }
  };

  return (
    <div className="space-y-1.5 pt-2">
      <label htmlFor={field} className="block text-xs text-t-tertiary">
        Address of the last page
      </label>
      <div className="flex items-center gap-2">
        <Input
          id={field}
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter') return;
            e.preventDefault();
            void send();
          }}
          placeholder="http://127.0.0.1/…"
          inputMode="url"
          autoComplete="off"
          spellCheck={false}
          className="min-w-0 flex-1"
          aria-invalid={refused ? true : undefined}
          data-testid="connector-paste-address"
        />
        <Button type="button" variant="secondary" disabled={!address.trim()} loading={sending} onClick={() => void send()}>
          Finish
        </Button>
      </div>
      {refused && (
        <p role="alert" className="break-words text-sm text-danger">
          {refused}
        </p>
      )}
    </div>
  );
}
