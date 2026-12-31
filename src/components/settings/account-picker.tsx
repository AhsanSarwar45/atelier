/**
 * Which of a provider's accounts a settings page is about.
 *
 * Every account has its own settings, MCP servers, plugins and files, so the
 * page cannot be drawn until one is chosen. The choice is in the address
 * (`&account=<id>`) so a link opens the right one; nothing chosen means the
 * account the server booted with (bw-2t1c.4).
 */
'use client';

import { useEffect, useState } from 'react';

import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { accountLabel } from '@/workbench/account-name';
import { SignedOutMark, useStanding } from '@/workbench/account-standing';
import { SYSTEM_PROFILE, type ProfileChoice, type Provider } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

/** The accounts of a provider. With no provider, or one that has no accounts, nothing is asked. */
export function useProfiles(provider: Provider | null | undefined): { profiles: ProfileChoice[] | null; unread: string | null } {
  const [profiles, setProfiles] = useState<ProfileChoice[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  useEffect(() => {
    setProfiles(null);
    setUnread(null);
    if (!provider) return;
    let live = true;
    sendCommand<{ profiles: ProfileChoice[] }>({ type: 'profiles.list', provider })
      .then((r) => live && setProfiles(r.profiles))
      .catch((e: unknown) => live && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [provider]);
  return { profiles, unread };
}

export function AccountPicker({
  provider,
  profiles,
  value,
  onChange,
  label = 'Account',
  className = 'w-full sm:w-64',
}: {
  provider: Provider;
  profiles: ProfileChoice[];
  /** The chosen profile id; the system account when none is named. */
  value: string | null;
  onChange: (profileId: string) => void;
  /** The control's accessible name. */
  label?: string;
  className?: string;
}) {
  const chosen = value ?? SYSTEM_PROFILE;
  const standing = useStanding(provider);
  return (
    <Select value={chosen} onValueChange={onChange}>
      <SelectTrigger className={className} aria-label={label} data-testid={`account-picker-${provider}`}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {profiles.map((p) => (
          <SelectItem key={p.id} value={p.id}>
            <span className="flex items-center gap-2">
              {accountLabel(p)}
              <SignedOutMark standing={standing?.[p.id]} />
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
