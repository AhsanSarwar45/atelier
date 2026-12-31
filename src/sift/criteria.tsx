/** The user's own criteria. */
'use client';

import { useState } from 'react';

import { Trash2 } from 'lucide-react';

import { SettingsGroup } from '@/components/settings/section';
import { SettingIcon } from '@/components/settings/setting-icon';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { toast } from '@/hooks/use-toast';
import { api, type Settings } from '@/sift/api';
import { why } from '@/sift/ask';
import { NumberField } from '@/sift/fields';
import { ICON } from '@/sift/icons';

const SUGGESTED: { points: number; texts: string[] }[] = [
  { points: 10, texts: ['Calm narration', 'Long, in-depth videos', 'Interviews', 'On-location footage', 'Maps, charts and documents', 'Expert talking to camera'] },
  { points: -10, texts: ['Fast cuts', 'Shouting or exaggerated reactions', 'Stock footage', 'Synthetic voice', 'Memes', 'Trailer-style editing'] },
];
const MOST = 20;

export function CustomCriteria({ custom, refetch }: { custom: Settings['custom']; refetch: () => void }) {
  const [adding, setAdding] = useState(false);
  const run = (work: Promise<unknown>) =>
    void work.then(refetch, (refused) => {
      toast({ title: 'Couldn’t save the criterion.', description: why(refused), variant: 'destructive' });
      refetch();
    });
  return (
    <SettingsGroup
      title="Your criteria"
      actions={
        <Button variant="outline" size="sm" disabled={custom.length >= MOST} onClick={() => setAdding(true)}>
          Add criterion
        </Button>
      }
    >
      {custom.length === 0 ? (
        <p className="px-3 py-3 text-sm text-t-muted">No criteria yet</p>
      ) : (
        <ul className="divide-y divide-border/40">
          {custom.map((one) => (
            <li key={one.id} className="flex items-center gap-3 px-3 py-2">
              <SettingIcon icon={<ICON.own />} />
              <span className="min-w-0 flex-1 text-sm text-t-secondary">{one.text}</span>
              <NumberField label={`Points for ${one.text}`} min={-100} max={100} value={one.points} onChange={(points) => run(api.changeCriterion(one.id, { points }))} />
              <Button mode="icon" size="sm" variant="ghost" aria-label="Delete" onClick={() => run(api.deleteCriterion(one.id))}>
                <Trash2 aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      )}
      {adding && <AddCriterion taken={custom.map((one) => one.text)} onClose={() => setAdding(false)} onAdded={refetch} />}
    </SettingsGroup>
  );
}

function AddCriterion({ taken, onClose, onAdded }: { taken: string[]; onClose: () => void; onAdded: () => void }) {
  const [text, setText] = useState('');
  const [points, setPoints] = useState(10);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const add = async () => {
    setBusy(true);
    setFailed(null);
    try {
      await api.addCriterion({ text: text.trim(), points });
      onAdded();
      onClose();
    } catch (refused) {
      setFailed(why(refused));
      setBusy(false);
    }
  };
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent shape="sheet" aria-describedby={undefined}>
        <form
          className="contents"
          onSubmit={(event) => {
            event.preventDefault();
            void add();
          }}
        >
          <DialogHeader>
            <DialogTitle>Add criterion</DialogTitle>
          </DialogHeader>
          <div role="group" aria-label="Suggestions" className="flex flex-wrap gap-1.5">
            {SUGGESTED.flatMap((kind) =>
              kind.texts.filter((one) => !taken.includes(one)).map((one) => (
                <Button
                  key={one}
                  type="button"
                  variant="outline"
                  size="xs"
                  aria-pressed={text === one}
                  onClick={() => {
                    setText(one);
                    setPoints(kind.points);
                  }}
                >
                  {one}
                </Button>
              )),
            )}
          </div>
          <div className="flex items-end gap-3">
            <Input aria-label="Criterion" placeholder="Criterion" maxLength={160} value={text} onChange={(event) => setText(event.target.value)} containerClassName="flex-1" />
            <NumberField label="Points" unit="points" min={-100} max={100} value={points} onChange={setPoints} />
          </div>
          {failed && (
            <p role="alert" className="text-sm text-danger">
              {failed}
            </p>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={text.trim().length < 2} loading={busy}>
              Add
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
