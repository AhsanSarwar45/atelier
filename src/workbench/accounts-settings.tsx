/**
 * The provider accounts this computer can start a chat on.
 *
 * A person with a work account and a personal one used to have to sign out of
 * one and into the other, because the whole app ran on whichever account the
 * provider's own directory contained. An account here is that directory, named:
 * the chat is started with the provider's program pointed at it, so two chats
 * can run on two accounts at the same time (server/src/workbench/profiles.rs).
 *
 * ## Why signing in happens here and not in a terminal
 *
 * It can still happen in a terminal: the provider's own sign-in command, with
 * its directory named, is exactly what this runs. But the directory is one this app made and named,
 * so a person who had to find it first would be reading a path out of a
 * settings screen and typing it back into a shell. The app knows the path, so
 * it runs the command.
 *
 * Nothing here ever sees a password or a token. The provider's own program
 * does the signing in, against its own directory, and this shows the link and
 * the code it printed.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { LogIn, Pencil, Plus, Star, Trash2 } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { accountLabel } from '@/workbench/account-name';
import { signedInWords } from '@/workbench/account-standing';
import { NO_DEFAULTS, readNewChatDefaults, saveNewChatProfile, type NewChatDefaults } from '@/workbench/new-chat-defaults';
import type { Provider, ProfileChoice, ProfileStanding } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { providersThatCan, useProviderList, useProviderName } from '@/workbench/providers';
import { useSignIn } from '@/workbench/sign-in-dialog';
import { sendCommand } from '@/workbench/use-session';

/** Everything known about one provider's accounts. */
interface ProviderAccounts {
  profiles: ProfileChoice[];
  standing: Record<string, ProfileStanding>;
}

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function AccountsSettings() {
  const [accounts, setAccounts] = useState<Record<string, ProviderAccounts> | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  /** The provider an account is being named for, if one is. */
  const [naming, setNaming] = useState<Provider | null>(null);
  const namingName = useProviderName(naming);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [defaults, setDefaults] = useState<NewChatDefaults>(NO_DEFAULTS);
  /** The account being renamed, and the name typed so far. */
  const [renaming, setRenaming] = useState<{ provider: Provider; id: string; name: string } | null>(null);

  useEffect(() => {
    readNewChatDefaults().then(setDefaults).catch(() => setDefaults(NO_DEFAULTS));
  }, []);

  const star = useCallback(async (provider: Provider, profileId: string) => {
    setRefused(null);
    try {
      setDefaults(await saveNewChatProfile(provider, profileId));
    } catch (e: unknown) {
      setRefused(said(e));
    }
  }, []);

  const list = useProviderList();
  const accounted = providersThatCan(list.providers, 'accounts');
  const asked = accounted.map((entry) => entry.provider).join(' ');
  const listed = list.read === 'ready';

  const read = useCallback(async () => {
    const next: Record<string, ProviderAccounts> = {};
    for (const provider of asked.split(' ').filter(Boolean)) {
      const { profiles } = await sendCommand<{ profiles: ProfileChoice[] }>({
        type: 'profiles.list',
        provider,
      });
      const { standing } = await sendCommand<{ standing: Record<string, ProfileStanding> }>({
        type: 'profiles.standing',
        provider,
      });
      next[provider] = { profiles, standing };
    }
    return next;
  }, [asked]);

  useEffect(() => {
    if (!listed) return;
    let gone = false;
    setUnread(null);
    read()
      .then((next) => !gone && setAccounts(next))
      .catch((e: unknown) => !gone && setUnread(said(e)));
    return () => {
      gone = true;
    };
  }, [read, listed, attempt]);

  const refresh = useCallback(() => {
    read()
      .then(setAccounts)
      .catch((e: unknown) => setRefused(said(e)));
  }, [read]);

  // Once it has ended one way or the other, the list underneath is wrong.
  const signing = useSignIn(refresh);
  const signIn = signing.start;

  const add = useCallback(
    async (provider: Provider) => {
      const called = name.trim();
      if (!called) return;
      setRefused(null);
      setBusy(`add-${provider}`);
      try {
        const { profile } = await sendCommand<{ profile: ProfileChoice }>({
          type: 'profile.create',
          provider,
          name: called,
        });
        setName('');
        setNaming(null);
        refresh();
        // An account with nothing signed into it is of no use, so the sign-in
        // follows straight on rather than waiting to be asked for.
        await signIn(provider, profile);
      } catch (e: unknown) {
        setRefused(said(e));
      } finally {
        setBusy(null);
      }
    },
    [name, refresh, signIn],
  );

  const remove = useCallback(
    async (provider: Provider, profile: ProfileChoice) => {
      setRefused(null);
      setBusy(profile.id);
      try {
        await sendCommand({ type: 'profile.delete', provider, profileId: profile.id });
        refresh();
      } catch (e: unknown) {
        setRefused(said(e));
      } finally {
        setBusy(null);
      }
    },
    [refresh],
  );

  const rename = useCallback(async () => {
    if (!renaming) return;
    const called = renaming.name.trim();
    if (!called) {
      setRenaming(null);
      return;
    }
    setRefused(null);
    setBusy(renaming.id);
    try {
      await sendCommand({ type: 'profile.rename', provider: renaming.provider, profileId: renaming.id, name: called });
      setRenaming(null);
      refresh();
    } catch (e: unknown) {
      setRefused(said(e));
    } finally {
      setBusy(null);
    }
  }, [renaming, refresh]);

  if (unread) {
    return (
      <ReadFailed
        what="Couldn’t load the accounts."
        why={unread}
        onRetry={() => setAttempt((n) => n + 1)}
      />
    );
  }
  if (!accounts) {
    return <p className="text-sm text-t-muted">Loading…</p>;
  }

  return (
    <div data-testid="accounts-settings">
      {accounted.map(({ provider, name, can }) => {
        const group = accounts[provider];
        if (!group) return null;
        return (
          <div key={provider} className="mb-6 last:mb-0" data-testid={`accounts-${provider}`}>
            <div className="mb-2 flex items-center gap-2">
              <ProviderIcon provider={provider} className="h-4 w-4" />
              <h3 className="text-sm font-medium text-t-primary">{name}</h3>
              {/* Beside the name it belongs to, rather than under the list:
                  the name it needs is asked for when it is clicked, so the
                  resting screen is the accounts and nothing else. */}
              <Button
                variant="outline"
                size="sm"
                className="ml-auto"
                title={typeof can.severalAccounts === 'string' ? can.severalAccounts : undefined}
                disabled={busy !== null || can.severalAccounts !== true}
                onClick={() => {
                  setName('');
                  setNaming(provider);
                }}
                data-testid={`account-add-${provider}`}
              >
                <Plus className="mr-1 h-3.5 w-3.5" />
                Add account
              </Button>
            </div>
            <Panel asChild tone="frame" inset="none" className="divide-y divide-border">
              <ul>
                {group.profiles.map((profile) => (
                  <li
                    key={profile.id}
                    className="grid grid-cols-[auto_minmax(0,1fr)] items-start gap-x-3 gap-y-2 px-3 py-3 sm:flex sm:items-center sm:gap-3 sm:py-2"
                    data-testid={`account-${provider}-${profile.id}`}
                  >
                    <Button
                      variant="ghost"
                      size="sm"
                      aria-label={`Use ${accountLabel(profile)} for new chats`}
                      aria-pressed={(defaults.profiles[provider] ?? 'system') === profile.id}
                      disabled={busy !== null}
                      onClick={() => void star(provider, profile.id)}
                      data-testid={`account-default-${provider}-${profile.id}`}
                    >
                      <Star className={(defaults.profiles[provider] ?? 'system') === profile.id ? 'h-3.5 w-3.5 fill-current text-warning' : 'h-3.5 w-3.5 text-t-muted'} />
                    </Button>
                    <div className="min-w-0 flex-1">
                      {renaming?.provider === provider && renaming.id === profile.id ? (
                        <Input
                          value={renaming.name}
                          autoFocus
                          aria-label="Account name"
                          className="h-7 text-sm"
                          onChange={(e) => setRenaming({ ...renaming, name: e.target.value })}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') void rename();
                            if (e.key === 'Escape') setRenaming(null);
                          }}
                          onBlur={() => void rename()}
                          data-testid={`account-rename-input-${provider}-${profile.id}`}
                        />
                      ) : (
                        <p className="flex min-w-0 flex-wrap items-center gap-x-1 gap-y-0.5 text-sm text-t-primary">
                          <span
                            className="min-w-0 break-words"
                            data-testid={`account-name-${provider}-${profile.id}`}
                          >
                            {accountLabel(profile)}
                          </span>
                          {(defaults.profiles[provider] ?? 'system') === profile.id && (
                            <Badge variant="secondary" size="sm">
                              Default
                            </Badge>
                          )}
                          <Button
                            variant="ghost"
                            size="2xs"
                            mode="icon"
                            aria-label={`Rename ${accountLabel(profile)}`}
                            className="text-t-muted"
                            onClick={() => setRenaming({ provider, id: profile.id, name: profile.name })}
                            data-testid={`account-rename-${provider}-${profile.id}`}
                          >
                            <Pencil className="h-3 w-3" />
                          </Button>
                        </p>
                      )}
                      <p className="break-words text-xs text-t-muted" data-testid={`account-standing-${provider}-${profile.id}`}>
                        {standingWords(group.standing[profile.id])}
                      </p>
                    </div>
                    <div className="col-start-2 flex flex-wrap items-center gap-2 sm:col-start-auto sm:flex-nowrap">
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={busy !== null || signing.busy}
                        onClick={() => void signIn(provider, profile)}
                        data-testid={`account-signin-${provider}-${profile.id}`}
                      >
                        <LogIn className="mr-1 h-3.5 w-3.5" />
                        {group.standing[profile.id]?.signedIn ? 'Sign in again' : 'Sign in'}
                      </Button>
                      {/* The system account is the directory the server booted
                          with. Removing it would delete the login somebody made in
                          a terminal, which this screen did not make and does not
                          get to discard. */}
                      {!profile.system && (
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={busy !== null}
                          aria-label={`Remove ${accountLabel(profile)}`}
                          onClick={() => void remove(provider, profile)}
                          data-testid={`account-remove-${provider}-${profile.id}`}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      )}
                    </div>
                  </li>
                ))}
  </ul>
            </Panel>
          </div>
        );
      })}

      {(refused ?? signing.refused) && (
        <p role="alert" className="mt-3 text-sm text-danger" data-testid="accounts-refused">
          {refused ?? signing.refused}
        </p>
      )}

      <Dialog open={naming !== null} onOpenChange={(open) => !open && setNaming(null)}>
        <DialogContent data-testid="account-new-dialog">
          <DialogHeader>
            <DialogTitle>{naming ? `Add ${namingName} account` : 'Add an account'}</DialogTitle>
            <DialogDescription className="sr-only">
              Enter a name for this account. You&apos;ll sign in next.
            </DialogDescription>
          </DialogHeader>
          <Input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && naming) void add(naming);
            }}
            placeholder="Work, Personal…"
            aria-label="Account name"
            data-testid={naming ? `account-new-${naming}` : 'account-new'}
          />
          <DialogFooter>
            <Button variant="outline" onClick={() => setNaming(null)}>
              Cancel
            </Button>
            <Button
              disabled={busy !== null || !name.trim()}
              onClick={() => naming && void add(naming)}
              data-testid="account-new-confirm"
            >
              Add
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {signing.dialog}
    </div>
  );
}

/** What is known about an account, in one line. */
function standingWords(standing: ProfileStanding | undefined): string {
  if (!standing) return 'Not checked';
  if (standing.unknown) return standing.unknown;
  if (!standing.signedIn) return 'Not signed in';
  const who = signedInWords(standing);
  return standing.plan ? `${who} · ${standing.plan}` : who;
}
