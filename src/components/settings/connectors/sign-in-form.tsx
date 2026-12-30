/**
 * What a service needs before it can be signed in to: which way, and for that
 * way the app's client ID or the key. A browser sign-in that needs neither
 * asks nothing here.
 */
'use client';

import { useId, useState, type ReactNode } from 'react';

import { AppWindow, Copy, ExternalLink, Eye, EyeOff, Globe, KeyRound, LogIn, SquareTerminal, Unlock } from 'lucide-react';

import { Segments, SheetHeading } from '@/components/settings/connectors/access-control';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { copyAndSay } from '@/lib/clipboard';
import type { ConnectorSignInKind, ServiceSignIn } from '@/workbench/connectors';

export interface SignInDraft {
  kind: ConnectorSignInKind;
  clientId: string;
  clientSecret: string;
  key: string;
  /** Another app than the one Atelier has. */
  otherApp: boolean;
}

/** Nothing has to be entered or done first. */
function isReady(way: ServiceSignIn): boolean {
  if (way.kind === 'program') return way.program?.ready === true;
  if (way.kind === 'oauth') return !way.app || way.app.saved;
  return way.kind === 'none';
}

export function firstDraft(ways: ServiceSignIn[], kind?: ConnectorSignInKind): SignInDraft {
  const way = ways.find((w) => w.kind === kind) ?? ways.find(isReady) ?? ways.find((w) => w.kind !== 'program') ?? ways[0];
  return { kind: way?.kind ?? 'none', clientId: '', clientSecret: '', key: '', otherApp: false };
}

export function chosenWay(ways: ServiceSignIn[], draft: SignInDraft): ServiceSignIn | undefined {
  return ways.find((way) => way.kind === draft.kind);
}

/** Whether the way asks for something on the screen. */
export function asksFirst(way: ServiceSignIn | undefined): boolean {
  return way !== undefined && way.kind !== 'none' && !(way.kind === 'oauth' && isReady(way));
}

function asksForApp(way: ServiceSignIn, draft: SignInDraft): boolean {
  return way.app !== undefined && (!way.app.saved || draft.otherApp);
}

/** Whether everything the chosen way asks for is there. */
export function isFilled(ways: ServiceSignIn[], draft: SignInDraft): boolean {
  const way = chosenWay(ways, draft);
  if (!way) return true;
  if (way.kind === 'key') return draft.key.trim() !== '';
  if (way.kind === 'program') return way.program?.ready === true;
  if (!asksForApp(way, draft)) return true;
  return draft.clientId.trim() !== '' && (!way.app!.needsSecret || draft.clientSecret.trim() !== '');
}

/** The part of a command that says how to sign in. */
export function signInFields(ways: ServiceSignIn[], draft: SignInDraft) {
  const way = chosenWay(ways, draft);
  const app = way && asksForApp(way, draft);
  return {
    origin: window.location.origin,
    ...(way && { signIn: way.kind }),
    ...(way?.kind === 'key' && { key: draft.key.trim() }),
    ...(app && { clientId: draft.clientId.trim() }),
    ...(app && draft.clientSecret.trim() && { clientSecret: draft.clientSecret.trim() }),
  };
}

/** "Token" for one that is called that, in any words around it. */
function keyWord(way: ServiceSignIn): string {
  return /token/i.test(way.key?.label ?? '') ? 'Token' : 'Key';
}

function wayName(way: ServiceSignIn): { label: string; icon: typeof KeyRound } {
  if (way.kind === 'program') return { label: way.program?.name ?? 'Program', icon: SquareTerminal };
  if (way.kind === 'key') return { label: keyWord(way), icon: KeyRound };
  if (way.kind === 'oauth') return { label: 'Browser', icon: Globe };
  return { label: 'No sign-in', icon: Unlock };
}

export function SignInForm({ service, ways, draft, onChange }: { service: string; ways: ServiceSignIn[]; draft: SignInDraft; onChange: (draft: SignInDraft) => void }) {
  const way = chosenWay(ways, draft);
  if (ways.length < 2 && !asksFirst(way) && !way?.app) return null;
  const set = (part: Partial<SignInDraft>) => onChange({ ...draft, ...part });
  return (
    <section className="space-y-3" data-testid="connector-sign-in-form">
      <SheetHeading icon={LogIn}>Sign-in</SheetHeading>
      {ways.length > 1 && (
        <Segments label="Sign-in" value={draft.kind} onChange={(kind) => set({ kind })} options={ways.map((w) => ({ value: w.kind, ...wayName(w) }))} testId="connector-way" />
      )}
      {way?.kind === 'program' && !way.program?.ready && (
        <p className="text-sm text-warning" role="status">
          {way.program?.name ?? 'The program'} is not signed in
        </p>
      )}
      {way?.kind === 'key' && (
        <SecretField
          label={way.key?.label ?? 'Key'}
          value={draft.key}
          onChange={(key) => set({ key })}
          testId="connector-key"
          beside={way.key?.page && <PageLink href={way.key.page}>Create {keyWord(way).toLowerCase()}</PageLink>}
        />
      )}
      {way?.app && (asksForApp(way, draft) ? <AppFields service={service} app={way.app} draft={draft} set={set} /> : <OtherApp onClick={() => set({ otherApp: true })} />)}
    </section>
  );
}

function OtherApp({ onClick }: { onClick: () => void }) {
  return (
    <Button type="button" mode="link" variant="dim" size="sm" onClick={onClick} data-testid="connector-other-app">
      <AppWindow /> Use another app
    </Button>
  );
}

/** The app a service wants made before it lets anyone sign in, in the order it is done. */
function AppFields({ service, app, draft, set }: { service: string; app: NonNullable<ServiceSignIn['app']>; draft: SignInDraft; set: (part: Partial<SignInDraft>) => void }) {
  return (
    <ol className="space-y-4">
      <Step number={1} title={`${service} app`}>
        <PageLink href={app.page} testId="connector-create-app">
          Create app
        </PageLink>
      </Step>
      {app.redirects.length > 0 && (
        <Step number={2} title="Redirect URLs">
          <ul className="space-y-1.5">
            {app.redirects.map((address) => (
              <li key={address} className="flex items-center gap-1 rounded-md border border-border/60 pl-3">
                <code className="min-w-0 flex-1 truncate py-2 text-xs text-t-primary">{address}</code>
                <CopyButton text={address} />
              </li>
            ))}
          </ul>
        </Step>
      )}
      <Step number={app.redirects.length > 0 ? 3 : 2} title="App credentials">
        <div className="space-y-3">
          <TextField label="Client ID" value={draft.clientId} onChange={(clientId) => set({ clientId })} testId="connector-client-id" />
          {app.needsSecret && <SecretField label="Client secret" value={draft.clientSecret} onChange={(clientSecret) => set({ clientSecret })} testId="connector-client-secret" />}
        </div>
      </Step>
    </ol>
  );
}

function Step({ number, title, children }: { number: number; title: string; children: ReactNode }) {
  return (
    <li className="flex gap-3">
      <span aria-hidden="true" className="flex size-6 shrink-0 items-center justify-center rounded-full bg-surface-overlay text-xs font-medium text-t-secondary">
        {number}
      </span>
      <div className="min-w-0 flex-1 space-y-2">
        <p className="text-sm font-medium leading-6 text-t-secondary">{title}</p>
        {children}
      </div>
    </li>
  );
}

function PageLink({ href, testId, children }: { href: string; testId?: string; children: ReactNode }) {
  return (
    <Button asChild variant="outline" size="sm">
      <a href={href} target="_blank" rel="noreferrer" data-testid={testId}>
        <ExternalLink /> {children}
      </a>
    </Button>
  );
}

function CopyButton({ text }: { text: string }) {
  return (
    <Button type="button" variant="ghost" mode="icon" size="sm" aria-label={`Copy ${text}`} onClick={() => copyAndSay(text, 'Copied')}>
      <Copy />
    </Button>
  );
}

export function TextField({
  label,
  value,
  onChange,
  placeholder,
  mono = true,
  testId,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  mono?: boolean;
  testId?: string;
}) {
  const id = useId();
  return (
    <div className="space-y-1.5">
      <label htmlFor={id} className="block text-sm text-t-tertiary">
        {label}
      </label>
      <Input id={id} value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} autoComplete="off" spellCheck={false} className={mono ? 'font-mono' : undefined} data-testid={testId} />
    </div>
  );
}

function SecretField({ label, value, onChange, beside, testId }: { label: string; value: string; onChange: (value: string) => void; beside?: ReactNode; testId?: string }) {
  const id = useId();
  return (
    <div className="space-y-1.5">
      <div className="flex min-h-8 flex-wrap items-center justify-between gap-2">
        <label htmlFor={id} className="text-sm text-t-tertiary">
          {label}
        </label>
        {beside}
      </div>
      <SecretInput id={id} name={label} value={value} onChange={onChange} testId={testId} />
    </div>
  );
}

/** A value nobody should read over a shoulder, with a button that shows it. */
export function SecretInput({
  id,
  name,
  value,
  onChange,
  placeholder,
  labelled = true,
  testId,
}: {
  id?: string;
  /** What it is, for the button, and for the field when it has no label of its own. */
  name: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  labelled?: boolean;
  testId?: string;
}) {
  const [shown, setShown] = useState(false);
  return (
    <Input
      id={id}
      type={shown ? 'text' : 'password'}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      placeholder={placeholder}
      aria-label={labelled ? undefined : name}
      autoComplete="off"
      spellCheck={false}
      className="font-mono"
      data-testid={testId}
      end={
        <Button type="button" variant="dim" mode="icon" size="xs" aria-label={shown ? `Hide ${name}` : `Show ${name}`} onClick={() => setShown((now) => !now)}>
          {shown ? <EyeOff /> : <Eye />}
        </Button>
      }
    />
  );
}
