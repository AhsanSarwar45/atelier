/**
 * Root access for chats: enabling it, and the passkeys for other devices.
 *
 * An agent asks for root access in its chat, and the user approves it there.
 * On the computer Atelier runs on, they approve with their password in the
 * system's password window, so enabling it needs nothing else. From another
 * device, such as a phone, nobody sees that window, so they approve with a
 * passkey added on that device. Adding one takes a setup code that only root
 * can make; the server gets it through the password window, or the user
 * types one made in a terminal. An agent running as this user has no password
 * to type.
 *
 * A passkey belongs to the address the app was opened at, so each device
 * adds its own.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { createPasskey, onTheComputer } from '@/workbench/root-access/passkey';
import { sendCommand } from '@/workbench/use-session';

/** Makes a setup code on the computer; sudo only finds the root helper by its full path. */
const CODE_COMMAND = 'sudo /usr/local/libexec/atelier/atelier-root-helper sudo enroll-code'; // the root helper's installed path
const said = (e: unknown) => (e instanceof Error ? e.message : String(e));
const passkeys = (count: number) => `${count} passkey${count === 1 ? '' : 's'}`;

/** `helper` is the version the root helper reports; version 1 does not send it. */
type Keys = { count: number; rpIds: string[]; helper?: number }; // root helper version
const rootHelperVersion = (keys: Keys): number => keys.helper ?? 1; // the root helper's version

/**
 * The root helper this app needs: 2 approves with the password window; 3
 * runs the commands a listed grant names; 4 takes no snapshot for a grant for
 * any command; 5 writes files in /proc/sys and /sys. Kept equal to `ROOT_HELPER_VERSION` in the root helper.
 */
export const ROOT_HELPER_VERSION = 5;
type Problem = { title: string; detail: string };

export function RootAccessSettings() {
  const [keys, setKeys] = useState<Keys | null | undefined>(undefined);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [withCode, setWithCode] = useState(false);
  const [code, setCode] = useState('');
  const [disabling, setDisabling] = useState(false);

  const read = useCallback(() => {
    sendCommand<Keys>({ type: 'sudo.keys' }).then(setKeys, () => setKeys(null));
  }, []);
  useEffect(read, [read]);

  const run = async (title: string, work: () => Promise<unknown>) => {
    setBusy(true);
    setProblem(null);
    try {
      await work();
      setWithCode(false);
      setCode('');
      read();
    } catch (e) {
      setProblem({ title, detail: said(e) });
    } finally {
      setBusy(false);
    }
  };

  const enable = () => run('Couldn’t enable root access', () => sendCommand({ type: 'sudo.setup' }));

  const add = () => run('Couldn’t add passkey', async () => {
    const made = await createPasskey();
    const typed = code.trim();
    await sendCommand({ type: 'sudo.enroll', ...(withCode && typed ? { code: typed } : {}), ...made });
  });

  const disable = () => {
    setDisabling(false);
    void run('Couldn’t disable root access', () => sendCommand({ type: 'sudo.disable' }));
  };

  if (keys === undefined) {
    return <p className="flex items-center gap-2 text-sm text-t-tertiary"><Spinner /> Loading…</p>;
  }

  const alert = problem && (
    <div role="alert" className="px-3 pb-2 text-sm">
      <p className="text-danger">{problem.title}</p>
      <p className="text-t-tertiary">{problem.detail}</p>
    </div>
  );

  if (keys === null) {
    return (
      <SettingsGroup description="Let chats run commands as root after you approve them.">
        <SettingRow label="Root access" description="Off">
          <Button size="sm" disabled={busy} onClick={() => void enable()}>
            {busy && <Spinner />} Enable
          </Button>
        </SettingRow>
        {alert}
      </SettingsGroup>
    );
  }

  const here = typeof location === 'undefined' ? '' : location.hostname;
  const local = onTheComputer(here);
  const works = keys.rpIds.includes(here);

  return (
    <SettingsGroup description="Let chats run commands as root after you approve them.">
      {rootHelperVersion(keys) < ROOT_HELPER_VERSION ? (
        <SettingRow label="Root access" description="Update required">
          <Button size="sm" disabled={busy} onClick={() => void run('Couldn’t update root access', () => sendCommand({ type: 'sudo.setup' }))}>
            {busy && <Spinner />} Update
          </Button>
        </SettingRow>
      ) : (
        <SettingRow label="Root access" description="On">
          <Button size="sm" variant="outline" disabled={busy} onClick={() => setDisabling(true)}>
            {busy && <Spinner />} Disable
          </Button>
        </SettingRow>
      )}
      <SettingRow
        label="Passkeys"
        description={local
          ? 'Open Atelier on your phone or another device to add a passkey there'
          : works
            ? 'Add a passkey to approve from this device'
            : `Open Atelier at ${keys.rpIds.join(' or ')} to add a passkey`}
      >
        <div className="flex items-center gap-3">
          <span className="text-sm text-t-secondary">{passkeys(keys.count)}</span>
          {!withCode && !local && (
            <Button size="sm" variant="outline" disabled={!works || busy} onClick={() => void add()}>
              {busy && <Spinner />} Add passkey
            </Button>
          )}
        </div>
      </SettingRow>
      {alert}
      {problem && !withCode && works && (
        <div className="px-3 pb-2">
          <Button size="sm" variant="ghost" onClick={() => { setWithCode(true); setProblem(null); }}>Use setup code</Button>
        </div>
      )}
      {withCode && (
        <SettingRow label="Setup code" description={<>On the computer, run <code className="font-mono break-all">{CODE_COMMAND}</code></>} stack>
          <form
            className="flex flex-col gap-2 sm:flex-row sm:items-center"
            onSubmit={(event) => { event.preventDefault(); void add(); }}
          >
            <Input
              aria-label="Setup code"
              inputMode="numeric"
              autoComplete="one-time-code"
              value={code}
              onChange={(event) => setCode(event.target.value)}
              className="sm:w-40"
              autoFocus
            />
            <div className="flex gap-2">
              <Button type="submit" size="sm" disabled={busy || !code.trim()}>
                {busy && <Spinner />} Add passkey
              </Button>
              <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => { setWithCode(false); setProblem(null); }}>
                Cancel
              </Button>
            </div>
          </form>
        </SettingRow>
      )}
      <AlertDialog open={disabling} onOpenChange={setDisabling}>
        <AlertDialogContent>
          <AlertDialogTitle>Disable root access?</AlertDialogTitle>
          <AlertDialogDescription>
            Approved grants end now, and chats can’t ask for root access. Passkeys are kept.
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={disable}>Disable</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </SettingsGroup>
  );
}
