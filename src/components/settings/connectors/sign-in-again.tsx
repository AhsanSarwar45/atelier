/**
 * Signing an existing connector in again. A browser sign-in opens its page on
 * the press itself. The others ask for the key or the app first.
 */
'use client';

import { useState } from 'react';

import { canSignIn } from '@/components/settings/connectors/parts';
import { SignInForm, asksFirst, chosenWay, firstDraft, isFilled, signInFields, type SignInDraft } from '@/components/settings/connectors/sign-in-form';
import { SignInWaiting } from '@/components/settings/connectors/sign-in-waiting';
import { useConnectorSignIn, type SignInPhase } from '@/components/settings/connectors/use-connector-sign-in';
import { reloadConnectors } from '@/components/settings/connectors/use-connectors';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { toast } from '@/hooks/use-toast';
import { connectorName, type Connector, type ConnectorService, type ServiceSignIn } from '@/workbench/connectors';

interface Signing {
  connector: Connector;
  ways: ServiceSignIn[];
  draft: SignInDraft;
}

function waysOf(connector: Connector, services: ConnectorService[]): ServiceSignIn[] {
  const ways = services.find((service) => service.id === connector.service)?.signIn;
  if (ways) return ways;
  // A custom server is signed in to the way it was found to want.
  if (connector.signIn === 'key') return [{ kind: 'key', key: { page: null, label: 'Token' } }];
  return [{ kind: connector.signIn }];
}

/** Sends a sign-in, or opens the dialog that asks what it needs. `onSignedIn` runs after the lists are read again. */
export function useSignInAgain(services: ConnectorService[], onSignedIn?: () => void) {
  const [signing, setSigning] = useState<Signing | null>(null);
  const { phase, start, stop } = useConnectorSignIn(() => {
    if (signing) toast({ title: `${connectorName(signing.connector)} connected` });
    setSigning(null);
    void reloadConnectors().then(onSignedIn);
  });

  const send = ({ connector, ways, draft }: Signing) =>
    void start({ type: 'connectors.sign-in', id: connector.id, ...signInFields(ways, draft) }, chosenWay(ways, draft)?.kind === 'oauth');

  const signIn = (connector: Connector) => {
    const ways = waysOf(connector, services);
    const next = { connector, ways, draft: firstDraft(ways, connector.signIn) };
    setSigning(next);
    if (canSignIn(connector) && !asksFirst(chosenWay(ways, next.draft))) send(next);
  };

  const dialog = signing && (
    <SignInDialog
      signing={signing}
      phase={phase}
      onDraft={(draft) => setSigning({ ...signing, draft })}
      onSend={() => send(signing)}
      onClose={() => {
        stop();
        setSigning(null);
      }}
    />
  );
  return { signIn, dialog };
}

function SignInDialog({ signing, phase, onDraft, onSend, onClose }: { signing: Signing; phase: SignInPhase; onDraft: (draft: SignInDraft) => void; onSend: () => void; onClose: () => void }) {
  const { connector, ways, draft } = signing;
  const name = connectorName(connector);
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent shape="sheet" data-testid="connector-sign-in">
        <DialogHeader>
          <DialogTitle>Sign in to {name}</DialogTitle>
          <DialogDescription className="sr-only">Sign in to {name}</DialogDescription>
        </DialogHeader>
        {phase.step === 'waiting' ? (
          <SignInWaiting id={phase.id} url={phase.url} onCancel={onClose} />
        ) : (
          <form
            className="space-y-4"
            onSubmit={(e) => {
              e.preventDefault();
              if (phase.step !== 'starting' && isFilled(ways, draft)) onSend();
            }}
          >
            <SignInForm service={connector.name} ways={ways} draft={draft} onChange={onDraft} />
            <SignInFailed phase={phase} />
            <DialogFooter>
              <Button type="button" variant="outline" onClick={onClose}>
                Cancel
              </Button>
              <SubmitSignIn phase={phase} disabled={!isFilled(ways, draft)}>
                Sign in
              </SubmitSignIn>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function SignInFailed({ phase }: { phase: SignInPhase }) {
  if (phase.step !== 'failed') return null;
  return (
    <p role="alert" className="break-words text-sm text-danger" data-testid="connector-sign-in-failed">
      {phase.error}
    </p>
  );
}

export function SubmitSignIn({ phase, disabled, children }: { phase: SignInPhase; disabled: boolean; children: string }) {
  return (
    <Button type="submit" disabled={disabled} loading={phase.step === 'starting'} data-testid="connector-submit">
      {phase.step === 'failed' ? 'Try again' : children}
    </Button>
  );
}
