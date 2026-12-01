/**
 * Root access for chats: the passkeys that may approve it.
 *
 * An agent asks for root access in its chat, and the owner approves it there
 * with a passkey. The root helper only trusts passkeys added here. Adding one
 * takes a setup code that only root can make (`sudo atelier sudo
 * enroll-code`, or the code `atelier sudo setup` prints), so an agent running
 * as this user cannot add a passkey of its own.
 *
 * A passkey belongs to the address the app was opened at, so each device the
 * owner approves from adds its own.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { Check, Copy } from 'lucide-react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { copyText } from '@/lib/clipboard';
import { createPasskey } from '@/workbench/root-access/passkey';
import { sendCommand } from '@/workbench/use-session';

const SETUP = 'atelier sudo setup';
const said = (e: unknown) => (e instanceof Error ? e.message : String(e));
const passkeys = (count: number) => `${count} passkey${count === 1 ? '' : 's'}`;

export function RootAccessSettings() {
  const [keys, setKeys] = useState<{ count: number; rpIds: string[] } | null | undefined>(undefined);
  const [adding, setAdding] = useState(false);
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const read = useCallback(() => {
    sendCommand<{ count: number; rpIds: string[] }>({ type: 'sudo.keys' })
      .then(setKeys, () => setKeys(null));
  }, []);
  useEffect(read, [read]);

  const add = async () => {
    setBusy(true);
    setProblem(null);
    try {
      const made = await createPasskey();
      await sendCommand({ type: 'sudo.enroll', code: code.trim(), ...made });
      setAdding(false);
      setCode('');
      read();
    } catch (e) {
      setProblem(said(e));
    } finally {
      setBusy(false);
    }
  };

  if (keys === undefined) {
    return <p className="flex items-center gap-2 text-sm text-t-tertiary"><Spinner /> Loading…</p>;
  }

  if (keys === null) {
    return (
      <SettingsGroup description="Let a chat run commands as root after you approve it with a passkey.">
        <SettingRow label="Not set up" description="Run this once in a terminal. It asks for your password and prints a setup code." stack>
          <div className="flex items-center gap-2">
            <Badge asChild variant="secondary" appearance="light" size="sm" className="flex-1 justify-start font-mono">
              <code>{SETUP}</code>
            </Badge>
            <Button
              size="sm"
              variant="outline"
              aria-label="Copy the setup command"
              onClick={() => {
                void copyText(SETUP).then(setCopied);
              }}
            >
              {copied ? <Check className="size-4" /> : <Copy className="size-4" />}
            </Button>
          </div>
        </SettingRow>
      </SettingsGroup>
    );
  }

  const here = typeof location === 'undefined' ? '' : location.hostname;
  const works = keys.rpIds.includes(here);

  return (
    <SettingsGroup description="Let a chat run commands as root after you approve it with a passkey.">
      <SettingRow
        label="Passkeys"
        description={works
          ? 'Add one on each device you approve from'
          : `Passkeys work at ${keys.rpIds.join(', ')}. Run atelier sudo setup again to add this address.`}
        stack={adding}
      >
        {adding ? (
          <form
            className="flex flex-col gap-2 sm:flex-row sm:items-center"
            onSubmit={(event) => { event.preventDefault(); void add(); }}
          >
            <Input
              aria-label="Setup code"
              placeholder="Setup code"
              inputMode="numeric"
              autoComplete="one-time-code"
              value={code}
              onChange={(event) => setCode(event.target.value)}
              className="sm:w-40"
              autoFocus
            />
            <div className="flex gap-2">
              <Button type="submit" size="sm" disabled={busy || !code.trim()}>
                {busy && <Spinner />} Add
              </Button>
              <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => { setAdding(false); setProblem(null); }}>
                Cancel
              </Button>
            </div>
          </form>
        ) : (
          <div className="flex items-center gap-3">
            <span className="text-sm text-t-secondary">{passkeys(keys.count)}</span>
            <Button size="sm" variant="outline" disabled={!works} onClick={() => setAdding(true)}>Add passkey</Button>
          </div>
        )}
      </SettingRow>
      {adding && (
        <p className="px-3 pb-2 text-xs text-t-tertiary">
          Get a code with <code className="font-mono">sudo atelier sudo enroll-code</code>. It works for 10 minutes.
        </p>
      )}
      {problem && <p role="alert" className="px-3 pb-2 text-sm text-danger">{problem}</p>}
    </SettingsGroup>
  );
}
