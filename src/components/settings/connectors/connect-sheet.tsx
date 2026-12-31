/**
 * Connecting one service or custom server: who gets it, what it may do, and
 * how it is signed in to, all chosen before anything is connected.
 */
'use client';

import { useState } from 'react';

import { Check } from 'lucide-react';

import { AccessControl } from '@/components/settings/connectors/access-control';
import { CustomForm, serverOf, type CustomDraft } from '@/components/settings/connectors/custom-form';
import { firstReach, sameAccount, type AddScope } from '@/components/settings/connectors/reach';
import { ReachEditor } from '@/components/settings/connectors/reach-editor';
import { SignInFailed, SubmitSignIn } from '@/components/settings/connectors/sign-in-again';
import { SignInForm, chosenWay, firstDraft, isFilled, signInFields } from '@/components/settings/connectors/sign-in-form';
import { SignInWaiting } from '@/components/settings/connectors/sign-in-waiting';
import { useConnectorSignIn } from '@/components/settings/connectors/use-connector-sign-in';
import { reloadConnectors } from '@/components/settings/connectors/use-connectors';
import { Button } from '@/components/ui/button';
import { DialogFooter } from '@/components/ui/dialog';
import { toast } from '@/hooks/use-toast';
import type { ConnectorAccess, ConnectorAccount, ConnectorList, ConnectorProjects, ConnectorService } from '@/workbench/connectors';

/** What is being connected. */
export type Subject = { service: ConnectorService } | { custom: CustomDraft };

export function ConnectForm({ subject, list, scope, onClose }: { subject: Subject; list: ConnectorList; scope: AddScope; onClose: () => void }) {
  const service = 'service' in subject ? subject.service : null;
  const ways = service?.signIn ?? [];
  const [custom, setCustom] = useState(() => ('custom' in subject ? subject.custom : null));
  const [reach, setReach] = useState(() => firstReach(scope, list.accounts));
  // Many custom servers do not say which of their tools only read.
  const [access, setAccess] = useState<ConnectorAccess>(service ? 'read' : 'write');
  const [signIn, setSignIn] = useState(() => firstDraft(ways));

  const name = service?.name ?? custom?.name.trim() ?? '';
  const { phase, start, stop } = useConnectorSignIn(() => {
    toast({ title: `${name} connected` });
    void reloadConnectors();
    onClose();
  });

  const server = custom && serverOf(custom);
  const signingIn = phase.step === 'waiting' || phase.step === 'done';
  const ready = service ? isFilled(ways, signIn) : server !== null;

  const connect = () => {
    if (!ready || phase.step === 'starting') return;
    const command = { type: 'connectors.connect', access, ...reach, ...signInFields(ways, signIn) } as const;
    if (service) void start({ ...command, service: service.id }, chosenWay(ways, signIn)?.kind === 'oauth');
    // Whether a custom server has a sign-in page is known once it has answered.
    else if (server) void start({ ...command, custom: server }, false);
  };

  const setAccount = (account: ConnectorAccount, projects: ConnectorProjects | null) =>
    setReach((was) => {
      const others = was.accounts.filter((r) => !sameAccount(r, account));
      return { ...was, accounts: projects ? [...others, { provider: account.provider, profileId: account.profileId, projects }] : others };
    });

  return (
    <>
      {phase.step === 'waiting' && <SignInWaiting id={phase.id} url={phase.url} onCancel={stop} />}
      {phase.step === 'done' && (
        <p role="status" className="flex items-center gap-2 text-sm text-t-secondary">
          <Check className="size-4 text-success" aria-hidden="true" /> Connected
        </p>
      )}
      {/* Hidden while it waits, so that Cancel comes back to it as it was. */}
      <form
        hidden={signingIn}
        className="min-w-0 space-y-6"
        onSubmit={(e) => {
          e.preventDefault();
          connect();
        }}
        data-testid="connector-connect-form"
      >
        {custom && <CustomForm draft={custom} onChange={setCustom} />}
        <ReachEditor
          reach={reach.accounts}
          newAccounts={reach.newAccounts}
          accounts={list.accounts}
          projects={list.projects}
          onAccount={setAccount}
          onNewAccounts={(newAccounts) => setReach((was) => ({ ...was, newAccounts }))}
        />
        <AccessControl value={access} onChange={setAccess} />
        {service && <SignInForm service={service.name} ways={ways} draft={signIn} onChange={setSignIn} />}
        <SignInFailed phase={phase} />
        <DialogFooter>
          <Button type="button" variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <SubmitSignIn phase={phase} disabled={!ready}>
            Connect
          </SubmitSignIn>
        </DialogFooter>
      </form>
    </>
  );
}
