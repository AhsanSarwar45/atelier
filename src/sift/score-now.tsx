/** Asks for one video to be scored before all others. */
'use client';

import { useState } from 'react';

import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { toast } from '@/hooks/use-toast';
import { api, type Video } from '@/sift/api';
import { why } from '@/sift/ask';
import { useStatus } from '@/sift/live';
import { pauseReason } from '@/sift/words';

export function Scoring() {
  return (
    <p role="status" className="flex items-center gap-2 text-sm text-t-secondary">
      <Spinner size="xs" />
      Scoring…
    </p>
  );
}

/** What the video waits for, once it was asked for. */
export function useWait(video: Video): string | null {
  const { data: status } = useStatus();
  if (!video.asked) return null;
  return (status && pauseReason(status)) ?? 'This video is scored next.';
}

/** The button, or what became of pressing it. */
export function ScoreNow({ video, refetch }: { video: Video; refetch: () => unknown }) {
  const [asking, setAsking] = useState(false);
  const wait = useWait(video);
  const ask = async () => {
    setAsking(true);
    try {
      await api.scoreNow(video.id);
      await refetch();
    } catch (error) {
      toast({ title: 'Couldn’t start scoring.', description: why(error), variant: 'destructive' });
    }
    setAsking(false);
  };
  if (video.scoring) return <Scoring />;
  if (wait) return <p className="text-sm text-t-secondary">{wait}</p>;
  return (
    <Button variant="outline" size="sm" loading={asking} onClick={ask}>
      Score now
    </Button>
  );
}
