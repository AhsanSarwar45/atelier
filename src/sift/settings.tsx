/**
 * Settings > Sift: its switch, and what can be done while it is disabled.
 * Everything else is loaded once it is enabled.
 */
'use client';

import { useState } from 'react';

import dynamic from 'next/dynamic';

import { PageTabs } from '@/components/settings/page-tabs';
import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { appPages } from '@/components/settings/settings-map';
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger } from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { ReadFailed } from '@/components/ui/read-failed';
import { Switch } from '@/components/ui/switch';
import { AgentChoice } from '@/sift/agent-choice';
import type { Agent } from '@/sift/api';
import { why } from '@/sift/ask';
import { deleteData, setEnabled, useSwitchState, type SwitchState } from '@/sift/switch';
import { count, size } from '@/sift/words';

const Enabled = dynamic(() => import('@/sift/settings-enabled').then((m) => m.EnabledSettings), { ssr: false });

const TABS = appPages().find((page) => page.id === 'sift')?.tabs ?? [];

export function SiftSettings({ tab, onTab }: { tab: string; onTab: (tab: string) => void }) {
  const { data: state, error, refetch } = useSwitchState();
  const [asking, setAsking] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  /** Runs one request, and shows why it was refused. */
  const run = async (request: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(null);
    try {
      await request();
      refetch();
      return true;
    } catch (refused) {
      setFailed(why(refused));
      return false;
    } finally {
      setBusy(false);
    }
  };

  if (!state) return error ? <ReadFailed what="Couldn’t load Sift’s settings." why={error.message} onRetry={refetch} /> : null;
  const { enabled, unsupported, data } = state;
  const wrong = failed ?? state.error;

  const running = enabled && !state.error;
  // A disabled Sift has only its switch, so there is nothing to put on other tabs.
  const open = running ? tab : 'general';
  const general = open === 'general' && (
    <>
      <SettingsGroup>
        <SettingRow label="Enable Sift" description={unsupported ?? 'Finds, scores and translates videos from YouTube, Bilibili and RuTube'} htmlFor="sift-enabled">
          <Switch
            id="sift-enabled"
            aria-label="Enable Sift"
            checked={enabled}
            disabled={busy || (!enabled && Boolean(unsupported))}
            onCheckedChange={(on) => (on ? setAsking(true) : void run(() => setEnabled(false)))}
          />
        </SettingRow>
        {!enabled && data.bytes > 0 && (
          <SettingRow label="Data" description={`${size(data.bytes)}, ${count(data.chats, 'chat')}`}>
            <DeleteData data={data} busy={busy} onDelete={() => void run(deleteData)} />
          </SettingRow>
        )}
      </SettingsGroup>
      {wrong && (
        <ReadFailed className="mb-8" what={enabled ? 'Couldn’t start Sift.' : 'Couldn’t change Sift.'} why={wrong} onRetry={enabled ? () => void run(() => setEnabled(true)) : undefined} />
      )}
      {asking && <EnableDialog state={state} busy={busy} failed={failed} onClose={() => setAsking(false)} onEnable={async (scoring) => (await run(() => setEnabled(true, scoring))) && setAsking(false)} />}
    </>
  );
  if (!running) return general;
  return (
    <PageTabs name="sift" tab={open} onOpen={onTab} tabs={TABS}>
      {general}
      <Enabled tab={open} oldApp={state.oldApp} />
    </PageTabs>
  );
}

function EnableDialog({ state, busy, failed, onClose, onEnable }: { state: SwitchState; busy: boolean; failed: string | null; onClose: () => void; onEnable: (scoring: Agent) => void }) {
  const { offered, suggested } = state.ai;
  const [agent, setAgent] = useState<Agent>({ provider: suggested?.provider ?? null, profile: suggested?.profile ?? null, model: suggested?.model ?? null, effort: suggested?.effort ?? null });
  const { bytes, disk } = state.download;
  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent shape="sheet">
        <DialogHeader>
          <DialogTitle>Enable Sift</DialogTitle>
          <DialogDescription>Sift downloads its video and speech programs, then searches and scores videos in the background.</DialogDescription>
        </DialogHeader>
        <dl className="grid grid-cols-2 gap-x-4 gap-y-1 text-sm">
          <dt className="text-t-tertiary">Download</dt>
          <dd className="text-right tabular-nums">{bytes > 0 ? size(bytes) : 'Already downloaded'}</dd>
          <dt className="text-t-tertiary">Disk space</dt>
          <dd className="text-right tabular-nums">{size(disk)}</dd>
        </dl>
        <div>
          <h3 className="mb-2 text-sm font-medium text-t-secondary">Scoring</h3>
          {offered.length > 0 ? <AgentChoice agent={agent} offered={offered} onChange={setAgent} /> : <p className="text-sm text-t-tertiary">No provider that can score videos is installed.</p>}
        </div>
        {failed && (
          <p role="alert" className="text-sm text-danger">
            {failed}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button onClick={() => onEnable(agent)} loading={busy}>
            Enable
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function DeleteData({ data, busy, onDelete }: { data: SwitchState['data']; busy: boolean; onDelete: () => void }) {
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button variant="outline" size="sm" disabled={busy}>
          Delete data
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Delete Sift’s data?</AlertDialogTitle>
          <AlertDialogDescription>
            {size(data.bytes)} and {count(data.chats, 'chat')} are deleted. This can’t be undone.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction onClick={onDelete}>Delete</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
