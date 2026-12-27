/** The page of one video: its player, and below it what Sift knows about it. */
'use client';

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';

import { useSearchParams } from 'next/navigation';

import { Bookmark, CircleCheckBig, ThumbsDown, ThumbsUp } from 'lucide-react';

import { BackLink } from '@/components/back-link';
import { Shell } from '@/components/shell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Progress } from '@/components/ui/progress';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { toast } from '@/hooks/use-toast';
import { PRODUCT_NAME } from '@/lib/identity';
import { cn } from '@/lib/utils';
import { api, type Card, type Video } from '@/sift/api';
import { why } from '@/sift/ask';
import { isTranslating, useCaptions, type Spoken } from '@/sift/captions';
import { CreatorLink, Facts, videoHref, VideoRow } from '@/sift/card';
import { Claims, External, Part, Score, Script, Sections, Sound, Sources, Viewpoint } from '@/sift/details';
import { Loading, OpenSettings } from '@/sift/guard';
import { changed, following } from '@/sift/list';
import { about, useStatus } from '@/sift/live';
import { loadLibrary, Player } from '@/sift/player/player';
import { VideoPlayer } from '@/sift/player/view';
import { prepare } from '@/sift/prepare';
import { count, language, pauseReason, SITE, siteAddress, titleOf } from '@/sift/words';
import { holdReload, isOutdated, onOutdated } from '@/workbench/live-wire';
import { useSynced } from '@/workbench/synced';

/** How many videos Up next has. */
const NEXT = 6;
/** The next one is made ready once this one has had time to start. */
const NEXT_AFTER = 5000;

// The program that plays is asked for with the page, not after it.
if (typeof window !== 'undefined') void loadLibrary().catch(() => {});

/** The videos after this one: from the list it was opened from, then from For you. */
function useNext(id: string): Card[] {
  const same = useMemo(() => following(id, NEXT) ?? [], [id]);
  const { data } = useSynced(same.length < NEXT ? 'sift:next' : null, about('videos'), () => api.videos({ view: 'forYou', limit: NEXT * 2 }), null);
  return useMemo(() => {
    const known = new Set([id, ...same.map((card) => card.id)]);
    return [...same, ...(data?.items.filter((card) => !known.has(card.id) && card.status === 'scored') ?? [])].slice(0, NEXT);
  }, [id, same, data]);
}

/** What the user marks, shown at once and kept by the server. */
function useMarks(video: Video | null, refetch: () => unknown) {
  const [marks, setMarks] = useState<Partial<Card>>({});
  const id = video?.id;
  useEffect(() => setMarks({}), [id]);
  const mark = useSteadyCallback(async (next: { rating?: -1 | 0 | 1; saved?: boolean; watched?: boolean }) => {
    if (!id) return;
    setMarks((now) => ({ ...now, ...next }));
    try {
      await api.mark(id, next);
      changed({ id, ...next });
      await refetch();
    } catch (error) {
      toast({ title: 'Couldn’t save the change.', description: why(error), variant: 'destructive' });
    }
    setMarks({});
  });
  return { marks, mark };
}

function Actions({ video, mark, children }: { video: Video; mark: ReturnType<typeof useMarks>['mark']; children?: React.ReactNode }) {
  const { rating, saved, watched } = video;
  const toggles = [
    { label: 'Like', icon: ThumbsUp, on: rating === 1, act: () => mark({ rating: rating === 1 ? 0 : 1 }) },
    { label: 'Dislike', icon: ThumbsDown, on: rating === -1, act: () => mark({ rating: rating === -1 ? 0 : -1 }) },
    { label: 'Save', icon: Bookmark, on: saved, act: () => mark({ saved: !saved }) },
    { label: 'Watched', icon: CircleCheckBig, on: watched, act: () => mark({ watched: !watched }) },
  ];
  return (
    <div className="flex flex-wrap items-center gap-2">
      {toggles.map(({ label, icon: Icon, on, act }) => (
        <Button key={label} variant="outline" size="sm" aria-pressed={on} onClick={act} className={cn(on && 'bg-accent text-accent-foreground')}>
          <Icon aria-hidden="true" className={cn(on && 'fill-current')} />
          {label}
        </Button>
      ))}
      <External href={siteAddress(video.id)}>Open on {SITE[video.site]}</External>
      {children}
    </div>
  );
}

/** Why there is no score, or no newer one, and what the user can do. */
function Unscored({ video, refetch }: { video: Video; refetch: () => unknown }) {
  const { data: status } = useStatus();
  const [asking, setAsking] = useState(false);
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
  if (video.scoring) {
    return (
      <p role="status" className="flex items-center gap-2 text-sm text-t-secondary">
        <Spinner size="xs" />
        Scoring…
      </p>
    );
  }
  if (video.status === 'scored' && !video.rescoreError) return null;
  if (status && !status.ready) {
    return (
      <Panel tone="attention" className="flex flex-wrap items-center justify-between gap-3 text-sm">
        <p>No scoring model is selected.</p>
        <OpenSettings />
      </Panel>
    );
  }
  const failed = video.rescoreError ?? video.error;
  const pause = status && video.asked ? pauseReason(status) : null;
  return (
    <Panel tone={failed ? 'danger' : 'default'} className="flex flex-wrap items-center justify-between gap-3 text-sm">
      <p>{failed ? `Couldn’t score this video: ${failed}` : video.asked ? (pause ?? 'This video is scored next.') : 'Not scored yet'}</p>
      {!video.asked && (
        <Button variant="outline" size="sm" loading={asking} onClick={ask}>
          Score now
        </Button>
      )}
    </Panel>
  );
}

function Translation({ video, spoken, refetch }: { video: Video; spoken: Spoken; refetch: () => unknown }) {
  if (video.subtitleStatus === 'failed') {
    const again = () => void api.translate(video.id).then(refetch, (error: unknown) => toast({ title: 'Couldn’t start the translation.', description: why(error), variant: 'destructive' }));
    return <ReadFailed what="Couldn’t translate this video." why={video.subtitleError ?? undefined} onRetry={again} />;
  }
  if (!isTranslating(video)) return null;
  const lines = spoken.lines ?? [];
  const percent = lines.length > 0 ? Math.floor((lines.filter((line) => line.en).length / lines.length) * 100) : 0;
  const from = video.language ? ` from ${language(video.language)}` : '';
  return (
    <div className="flex flex-col gap-1.5 text-sm text-t-secondary">
      <p role="status">
        Translating{from}
        {percent > 0 ? `, ${percent}%` : '…'}
      </p>
      <Progress value={percent} indeterminate={percent === 0} size="xs" aria-label="Translation" />
    </div>
  );
}

function Title({ video }: { video: Video }) {
  const title = titleOf(video);
  const { creatorReputation: reputation, creatorScored } = video;
  return (
    <header className="flex flex-col gap-1.5">
      <h1 className="text-balance text-xl font-semibold leading-snug text-t-primary">{title}</h1>
      {video.title && video.title !== title && (
        <p lang={video.language ?? undefined} className="text-sm text-t-tertiary">
          {video.title}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-t-secondary">
        <CreatorLink card={video} className="font-medium" />
        {reputation !== null && creatorScored > 0 && (
          <span className="text-t-tertiary">
            Creator reputation {Math.round(reputation)}, from {count(creatorScored, 'video')}
          </span>
        )}
        <Facts card={video} />
        {video.topic && (
          <Badge size="sm" variant="secondary">
            <span>{video.topic}</span>
          </Badge>
        )}
      </div>
    </header>
  );
}

/** Keeps the page while Atelier is updated, and offers the reload instead. */
function Reload() {
  const outdated = useSyncExternalStore(onOutdated, isOutdated, () => false);
  useEffect(holdReload, []);
  if (!outdated) return null;
  return (
    <Button size="sm" className="ml-auto" onClick={() => window.location.reload()}>
      Reload
    </Button>
  );
}

export function VideoPage() {
  const params = useSearchParams();
  const id = params.get('id') ?? '';
  const from = params.get('t');
  const { data, error, loaded, refetch } = useSynced(id ? `sift:video:${id}` : null, about('videos'), () => api.video(id), null);
  const { marks, mark } = useMarks(data, refetch);
  const video = useMemo(() => data && { ...data, ...marks }, [data, marks]);
  const [player] = useState(() => new Player());
  const [full, setFull] = useState(false);
  const theater = useSyncExternalStore(player.subscribe, () => player.state().theater, () => false);
  const spoken = useCaptions(video);
  const next = useNext(id);
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    document.title = `${video ? titleOf(video) : 'Sift'} | ${PRODUCT_NAME}`;
  }, [video]);

  const opened = data?.id ?? null;
  useEffect(() => {
    if (!data) return;
    const at = from === null || !Number.isFinite(Number(from)) ? null : Number(from);
    player.onWatched = () => changed({ id: data.id, watched: true });
    player.open(data, at);
    const { voice } = player.state();
    // The player itself says what is wrong with the video.
    void api.prepare(data.id, { opened: true, at: Math.floor(player.at()), english: data.subtitleStatus !== null && voice === 'english' }).catch(() => {});
    scroller.current?.scrollTo(0, 0);
    // A video is opened once, however often its data changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player, opened]);

  useEffect(() => {
    const save = () => player.save();
    const hidden = () => document.visibilityState === 'hidden' && player.save();
    window.addEventListener('pagehide', save);
    document.addEventListener('visibilitychange', hidden);
    return () => {
      window.removeEventListener('pagehide', save);
      document.removeEventListener('visibilitychange', hidden);
      player.close();
    };
  }, [player]);

  const following1 = next[0]?.id ?? null;
  useEffect(() => {
    if (!following1 || !opened) return;
    const timer = setTimeout(() => prepare(following1), NEXT_AFTER);
    return () => clearTimeout(timer);
  }, [following1, opened]);

  const goNext = useCallback(() => {
    if (following1) window.history.pushState(null, '', videoHref(following1));
  }, [following1]);
  const save = useCallback(() => {
    if (!video) return;
    void mark({ saved: !video.saved });
    player.say(video.saved ? 'Removed from saved' : 'Saved');
  }, [video, mark, player]);
  const play = useCallback(
    (at: number) => {
      player.seek(at);
      player.play();
      scroller.current?.scrollTo({ top: 0, behavior: 'smooth' });
    },
    [player],
  );

  return (
    <Shell
      bar={
        <>
          <BackLink href="/sift" />
          <span className="truncate text-lg font-semibold">Sift</span>
          <Reload />
        </>
      }
    >
      <main className="relative flex min-h-0 flex-1">
        <div ref={scroller} className="min-h-0 min-w-0 flex-1 overflow-y-auto">
          <div
            className={cn('sticky top-0 bg-black lg:static', full ? 'z-50' : 'z-20')}
            style={{ '--stage-height': theater ? 'calc(100dvh - 11rem)' : 'min(60dvh, 100vw)' } as React.CSSProperties}
          >
            <div className={cn('mx-auto w-full', !theater && 'lg:max-w-[--page-width] lg:[--stage-height:none]')} style={{ '--page-width': PAGE_WIDTH } as React.CSSProperties}>
              <VideoPlayer player={player} video={video} spoken={spoken} onNext={following1 ? goNext : null} onSave={save} onFull={setFull} />
            </div>
          </div>
          {error && !video ? (
            <ReadFailed className="m-4" what="Couldn’t load this video." why={error.message} onRetry={refetch} />
          ) : !video ? (
            loaded || !id ? <ReadFailed className="m-4" what="Couldn’t load this video." why="The address has no video." /> : <Loading />
          ) : (
            <div className="mx-auto flex w-full max-w-[--page-width] flex-col gap-8 px-4 py-5 lg:grid lg:grid-cols-[minmax(0,1fr)_20rem] lg:items-start lg:gap-x-10" style={{ '--page-width': PAGE_WIDTH } as React.CSSProperties}>
              <div className="contents min-w-0 lg:flex lg:flex-col lg:gap-8">
                <div className="order-1 flex flex-col gap-4">
                  <Title video={video} />
                  <Actions video={video} mark={mark} />
                  <Unscored video={video} refetch={refetch} />
                  <Translation video={video} spoken={spoken} refetch={refetch} />
                  {video.verdict && <p className="max-w-prose text-base leading-relaxed text-t-primary">{video.verdict}</p>}
                  {video.summary && <p className="max-w-prose text-sm leading-relaxed text-t-secondary">{video.summary}</p>}
                </div>
                <div className="order-3 flex max-w-3xl flex-col gap-8">
                  {video.chapters.length > 0 && <Sections chapters={video.chapters} onSeek={play} />}
                  {video.claims.length > 0 ? <Claims claims={video.claims} checked={video.claimsChecked} onSeek={play} /> : video.score !== null && <Part title="Claims"><p className="text-sm text-t-secondary">No claims to check</p></Part>}
                  <Viewpoint video={video} />
                  {video.sources.length > 0 && <Sources sources={video.sources} />}
                  {video.soundReport && <Sound report={video.soundReport} onSeek={play} />}
                  <Script video={video} />
                </div>
              </div>
              <div className="contents min-w-0 lg:flex lg:flex-col lg:gap-8">
                <div className="order-2 empty:hidden">
                  <Score video={video} />
                </div>
                {next.length > 0 && (
                  <Part title="Up next" className="order-4">
                    <div className="flex flex-col gap-4">
                      {next.map((card) => (
                        <VideoRow key={card.id} card={card} />
                      ))}
                    </div>
                  </Part>
                )}
              </div>
            </div>
          )}
        </div>
      </main>
    </Shell>
  );
}

/** As wide as the player may be so that its controls and the title are seen without scrolling. */
const PAGE_WIDTH = 'max(60rem, calc((100dvh - 13rem) * 16 / 9))';
