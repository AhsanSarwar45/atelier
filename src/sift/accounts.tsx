/** The optional accounts of the video sites. */
'use client';

import { useState } from 'react';

import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger } from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { ReadFailed } from '@/components/ui/read-failed';
import { Textarea } from '@/components/ui/textarea';
import { toast } from '@/hooks/use-toast';
import { type AccountSite, api } from '@/sift/api';
import { why } from '@/sift/ask';
import { Named } from '@/sift/fields';
import { about } from '@/sift/live';
import { SITE } from '@/sift/words';
import { useSynced } from '@/workbench/synced';

const USE: Record<AccountSite, string> = { youtube: 'Used only when you open a video', bilibili: 'Also used for captions in the background' };

export function AccountRows() {
  const { data, error, refetch } = useSynced('sift:accounts', about('settings'), api.accounts, null);
  const [connecting, setConnecting] = useState<AccountSite | null>(null);
  if (!data) return error ? <ReadFailed what="Couldn’t load the accounts." why={error.message} onRetry={refetch} /> : null;
  const disconnect = (site: AccountSite) =>
    void api.deleteAccount(site).then(refetch, (refused) => toast({ title: 'Couldn’t disconnect the account.', description: why(refused), variant: 'destructive' }));
  return (
    <>
      {(Object.keys(USE) as AccountSite[]).map((site) => (
        <Named key={site} name={`${SITE[site]} account`} description={USE[site]}>
          <span className="text-sm text-t-tertiary">{data[site].added ? 'Connected' : 'Not connected'}</span>
          {data[site].added ? (
            <AlertDialog>
              <AlertDialogTrigger asChild>
                <Button variant="outline" size="sm">
                  Disconnect
                </Button>
              </AlertDialogTrigger>
              <AlertDialogContent>
                <AlertDialogHeader>
                  <AlertDialogTitle>Disconnect the {SITE[site]} account?</AlertDialogTitle>
                  <AlertDialogDescription>Its cookies are deleted from this computer.</AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                  <AlertDialogCancel>Cancel</AlertDialogCancel>
                  <AlertDialogAction onClick={() => disconnect(site)}>Disconnect</AlertDialogAction>
                </AlertDialogFooter>
              </AlertDialogContent>
            </AlertDialog>
          ) : (
            <Button variant="outline" size="sm" onClick={() => setConnecting(site)}>
              Connect
            </Button>
          )}
        </Named>
      ))}
      {connecting && <Connect site={connecting} warning={data[connecting].warning} onClose={() => setConnecting(null)} onDone={refetch} />}
    </>
  );
}

/** The warning first; the cookies are asked for only after it. */
function Connect({ site, warning, onClose, onDone }: { site: AccountSite; warning: string; onClose: () => void; onDone: () => void }) {
  const [warned, setWarned] = useState(false);
  const [cookies, setCookies] = useState('');
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const connect = async () => {
    setBusy(true);
    setFailed(null);
    try {
      await api.addAccount(site, cookies);
      onDone();
      onClose();
    } catch (refused) {
      setFailed(why(refused));
      setBusy(false);
    }
  };
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent shape="sheet">
        <DialogHeader>
          <DialogTitle>Connect a {SITE[site]} account</DialogTitle>
          <DialogDescription>{warned ? `Export the cookies of ${SITE[site]} from your browser in the Netscape format, and paste the file’s text.` : warning}</DialogDescription>
        </DialogHeader>
        {warned && <Textarea aria-label="Cookies" autoFocus autoComplete="off" spellCheck={false} rows={6} className="font-mono text-xs" value={cookies} onChange={(event) => setCookies(event.target.value)} />}
        {failed && (
          <p role="alert" className="text-sm text-danger">
            {failed}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          {warned ? (
            <Button onClick={() => void connect()} disabled={!cookies.trim()} loading={busy}>
              Connect
            </Button>
          ) : (
            <Button onClick={() => setWarned(true)}>Continue</Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
