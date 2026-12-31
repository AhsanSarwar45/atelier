/**
 * The pieces a connector is drawn with on every screen: its icon and name, the
 * accounts and projects it reaches as chips, its access, and the button that
 * signs it in again.
 */
'use client';

import type { ReactNode } from 'react';

import { ChevronRight, Eye, Folder, LogIn, Pencil, Users } from 'lucide-react';

import { reachChips } from '@/components/settings/connectors/reach';
import { KindIcon } from '@/components/settings/kind-icon';
import { StateDot } from '@/components/settings/library-list';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { accountLabel } from '@/workbench/account-name';
import { connectorName, type Connector, type ConnectorAccess, type ConnectorAccountChoice, type ConnectorProject, type ConnectorState } from '@/workbench/connectors';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { providerName, useProviders } from '@/workbench/providers';

/** What an account is called: a provider without accounts goes by its own name. */
export function useAccountName(): (account: ConnectorAccountChoice) => string {
  const providers = useProviders();
  return (account) =>
    account.name === null ? providerName(providers, account.provider) : accountLabel({ name: account.name, system: account.profileId === SYSTEM_PROFILE });
}

/** An account's provider icon and name. `children` follow the name. */
export function AccountName({ account, iconClassName = 'size-4', className, children }: { account: ConnectorAccountChoice; iconClassName?: string; className?: string; children?: ReactNode }) {
  const name = useAccountName()(account);
  return (
    <span className={cn('flex min-w-0 items-center gap-2', className)}>
      {/* Beside its own name the icon has nothing to add for a screen reader. */}
      <span aria-hidden={account.name === null || undefined} className="flex shrink-0">
        <ProviderIcon provider={account.provider} className={iconClassName} />
      </span>
      <span className="truncate">{name}</span>
      {children}
    </span>
  );
}

function Chip({ children, title }: { children: ReactNode; title?: string }) {
  return (
    <Badge variant="outline" className="max-w-full font-normal text-t-secondary" title={title}>
      {children}
    </Badge>
  );
}

export function AccountChip({ account, projects }: { account: ConnectorAccountChoice; projects?: string | null }) {
  return (
    <Chip>
      <AccountName account={account} iconClassName="size-3.5" className="gap-1.5">
        {projects && <span className="min-w-0 truncate text-t-muted">· {projects}</span>}
      </AccountName>
    </Chip>
  );
}

export function ProjectsChip({ children }: { children: string }) {
  return (
    <Chip>
      <Folder aria-hidden="true" />
      <span className="truncate">{children}</span>
    </Chip>
  );
}

export function AllAccountsChip() {
  return (
    <Chip>
      <Users aria-hidden="true" />
      <span>All accounts</span>
    </Chip>
  );
}

/** The accounts and projects a connector reaches. */
export function ReachChips({ connector, accounts, projects }: { connector: Connector; accounts: ConnectorAccountChoice[]; projects: ConnectorProject[] }) {
  const chips = reachChips(connector.accounts, accounts, projects);
  return (
    <>
      {chips.everyAccount && <AllAccountsChip />}
      {chips.accounts.map((chip) => (
        <AccountChip key={`${chip.account.provider}:${chip.account.profileId}`} account={chip.account} projects={chip.projects} />
      ))}
      {!chips.everyAccount && chips.accounts.length === 0 && (
        <Chip>
          <Users aria-hidden="true" />
          <span>No accounts</span>
        </Chip>
      )}
      {chips.projects && <ProjectsChip>{chips.projects}</ProjectsChip>}
    </>
  );
}

export function BuiltIn() {
  return (
    <Badge variant="secondary" size="sm">
      Built-in
    </Badge>
  );
}

const ACCESS = { read: { label: 'Read only', Icon: Eye }, write: { label: 'Read and write', Icon: Pencil } } as const;

export function AccessMark({ access, className }: { access: ConnectorAccess; className?: string }) {
  const { label, Icon } = ACCESS[access];
  return (
    <span className={cn('flex shrink-0 items-center gap-1.5 text-sm text-t-muted', className)}>
      <Icon className="size-3.5" aria-hidden="true" />
      {label}
    </span>
  );
}

const DOT = { connected: 'good', signedOut: 'warn', failed: 'bad' } as const;
const STATE = { connected: 'Connected', signedOut: 'Sign-in expired', failed: 'Not working' } as const;

export function ConnectorDot({ state, className }: { state: ConnectorState; className?: string }) {
  return (
    <span className={cn('flex shrink-0', className)}>
      <StateDot tone={DOT[state]} />
      <span className="sr-only">{STATE[state]}</span>
    </span>
  );
}

/**
 * The line under a connector's name: what is wrong with it, or who it is signed
 * in as. `reach` follows that in a row with no room for chips.
 */
export function ConnectorLine({ connector, reach, className }: { connector: Pick<Connector, 'state' | 'problem' | 'address' | 'runs'>; reach?: string | null; className?: string }) {
  if (connector.state === 'signedOut') return <span className={cn('block truncate text-warning', className)}>{connector.problem ?? STATE.signedOut}</span>;
  if (connector.state === 'failed') return <span className={cn('line-clamp-2 block break-words text-danger', className)}>{connector.problem ?? STATE.failed}</span>;
  const line = connector.address ?? (connector.runs === 'computer' ? 'Runs on this computer' : null);
  if (!line && !reach) return null;
  return (
    <span className={cn('block truncate text-t-muted', !line && 'row-wide:hidden', className)}>
      {line}
      {reach && (
        <span className="row-wide:hidden">
          {line && ' · '}
          {reach}
        </span>
      )}
    </span>
  );
}

export function ConnectorIcon({ icon, className }: { icon: string | null; className?: string }) {
  return <KindIcon kind="server" src={icon} className={className} />;
}

/** Whether signing in again can bring it back. */
export function canSignIn(connector: Pick<Connector, 'signIn'>): boolean {
  return connector.signIn !== 'none';
}

/** Short on a phone, and in a row that is always narrow (`short`). A thumb can press the space around it. */
export function SignInAgain({ onClick, disabled, name, className, short }: { onClick: () => void; disabled?: boolean; name: string; className?: string; short?: boolean }) {
  return (
    <Button
      variant="outline"
      size="sm"
      disabled={disabled}
      className={cn("relative shrink-0 border-warning/60 text-warning before:absolute before:-inset-1.5 before:content-[''] hover:bg-warning/10 hover:text-warning md:before:hidden", className)}
      aria-label={`Sign in to ${name} again`}
      onClick={onClick}
    >
      {!short && <LogIn className="max-md:hidden" />}
      <span>
        Sign in{!short && <span className="max-md:hidden"> again</span>}
      </span>
    </Button>
  );
}

/** A switch in a row, with the reason when it cannot be used. The place around it is a thumb wide. */
export function RowSwitch({ label, checked, onChange, disabled, why, testId }: { label: string; checked: boolean; onChange: (on: boolean) => void; disabled?: boolean; why?: string; testId?: string }) {
  const control = <Switch aria-label={label} checked={checked} disabled={disabled || why !== undefined} onCheckedChange={onChange} data-testid={testId} />;
  return (
    <span className="relative flex min-h-11 shrink-0 items-center px-1">
      <Tooltip label={why}>{control}</Tooltip>
    </span>
  );
}

/**
 * A row that opens something and can hold controls of its own. The button that
 * opens it is laid over the whole row. A control in it needs `relative`.
 * `expanded` is for a row that opens what stands under it. `action` is a
 * control that takes the chevron's place on a phone.
 */
export function OpenRow({
  label,
  onOpen,
  expanded,
  action,
  className,
  children,
  openTestId,
  ...rest
}: {
  label: string;
  onOpen: () => void;
  expanded?: boolean;
  action?: ReactNode;
  className?: string;
  children: ReactNode;
  openTestId?: string;
  'data-testid'?: string;
}) {
  return (
    <div className={cn('relative flex min-h-14 items-center gap-3 px-3 py-2.5 [container:row/inline-size] transition-colors has-[>button:hover]:bg-accent/40', className)} data-testid={rest['data-testid']}>
      <button
        type="button"
        aria-label={label}
        aria-expanded={expanded}
        onClick={onOpen}
        className="absolute inset-0 rounded-[inherit] outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        data-testid={openTestId ?? (rest['data-testid'] && `${rest['data-testid']}-open`)}
      />
      {children}
      {action}
      <ChevronRight className={cn('order-1 size-4 shrink-0 text-t-muted transition-transform', expanded && 'rotate-90', action && 'max-md:hidden')} aria-hidden="true" />
    </div>
  );
}

/**
 * A connector in a list where it is switched on and off. `chips` say where else
 * it reaches, and `reach` says it in the line under the name where they do not fit.
 */
export function SwitchRow({
  connector,
  place,
  on,
  onSwitch,
  chips,
  reach,
  onSignIn,
  onOpen,
  expanded,
}: {
  connector: Connector;
  /** What it is switched for: an account or a project. */
  place: string;
  on: boolean;
  onSwitch: (on: boolean) => void;
  chips?: ReactNode;
  reach?: string | null;
  onSignIn: () => void;
  onOpen: () => void;
  expanded?: boolean;
}) {
  const name = connectorName(connector);
  const expired = connector.state === 'signedOut' && canSignIn(connector);
  return (
    <OpenRow label={expanded === undefined ? `Open ${name}` : `Accounts with ${name}`} onOpen={onOpen} expanded={expanded} data-testid={`connector-${connector.id}`}>
      <ConnectorIcon icon={connector.icon} />
      <div className="flex min-w-0 flex-1 items-center gap-4">
        <div className="min-w-0 flex-1 row-wide:w-52 row-wide:flex-none">
          <p className="flex min-w-0 items-center gap-2">
            <span className="truncate text-sm font-medium text-t-primary">{name}</span>
            {connector.builtIn && <BuiltIn />}
          </p>
          <ConnectorLine connector={connector} reach={reach} className="text-xs max-md:line-clamp-1" />
        </div>
        {chips && <div className="hidden min-w-0 flex-wrap items-center gap-1.5 row-wide:flex">{chips}</div>}
        {expired && <SignInAgain name={name} onClick={onSignIn} />}
      </div>
      <RowSwitch label={`${name} in ${place}`} checked={on} onChange={onSwitch} testId={`connector-switch-${connector.id}`} />
    </OpenRow>
  );
}
