/** The page of one video: its player, and below it what Sift knows about it. */
'use client';

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';

import { Bookmark, CircleCheckBig, ExternalLink, ThumbsDown, ThumbsUp, type LucideIcon } from 'lucide-react';

import { BackLink } from '@/components/back-link';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Tooltip } from '@/components/ui/tooltip';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { toast } from '@/hooks/use-toast';
import { motionAllowed } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { api, type Card, type Video } from '@/sift/api';
import { why } from '@/sift/ask';
import { Frame } from '@/sift/bar';
import { isTranslating, isUntranslated, useCaptions, type Spoken } from '@/sift/captions';
import { CreatorLink, Facts, VideoRow } from '@/sift/card';
import { VideoChats } from '@/sift/chat';
import { inOrder } from '@/sift/claims';
import { Detail, DetailList } from '@/sift/detail-list';
import { ClaimCounts, Part } from '@/sift/details';
import { Loading, OpenSettings } from '@/sift/guard';
import { ICON } from '@/sift/icons';
import { changed, following } from '@/sift/list';
import { about, useStatus } from '@/sift/live';
import { PanelButtons, SidePanel, usePanel } from '@/sift/panel';
import type { ChangeAddress } from '@/sift/paths';
import { useFloatingWindow } from '@/sift/player/floating';
import { loadLibrary, Player, usePlayer } from '@/sift/player/player';
import { useSheet } from '@/sift/player/sheet';
import { hasSubstitute } from '@/sift/player/stage';
import { VideoPlayer } from '@/sift/player/view';
import { prepare } from '@/sift/prepare';
import { level, ProgressRing } from '@/sift/ring';
import { ScoreChanges, ScoreRing } from '@/sift/score';
import { ScoreNow, Scoring, useWait } from '@/sift/score-now';
import { SearchVideos } from '@/sift/search';
import { SectionLinks } from '@/sift/sections';
import { Status } from '@/sift/status';
import { useTitle } from '@/sift/title';
import { Transcript } from '@/sift/transcript';
import { usePlayerLayout, useVideoTransition } from '@/sift/video-motion';
import { useTab, VideoTabs, type TabId } from '@/sift/video-tabs';
import { accountPause, count, language, SITE, siteAddress, titleOf } from '@/sift/words';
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

function Toggle({ label, icon: Icon, on, act, word }: { label: string; icon: LucideIcon; on: boolean; act: () => void; /** Its name is always shown, not only where there is room, and it takes the spare width of its row. */ word?: boolean }) {
  return (
    <Tooltip label={label}>
      <Button variant="outline" size="sm" aria-label={label} aria-pressed={on} onClick={act} className={cn(word && ACTIONS.fill, on && 'bg-accent text-accent-foreground')}>
        <Icon aria-hidden="true" className={cn('transition-transform duration-200 active:scale-90 motion-reduce:transition-none', on && 'fill-current')} />
        <span className={cn(!word && ACTIONS.word)}>{label}</span>
      </Button>
    </Tooltip>
  );
}

/** One row where there is room. On a phone the marks and the panels are a row each, both as wide as the page. */
function Actions({ video, mark, children }: { video: Video; mark: ReturnType<typeof useMarks>['mark']; children?: React.ReactNode }) {
  const { rating, saved, watched } = video;
  const site = `Open on ${SITE[video.site]}`;
  return (
    <div className="[container:actions/inline-size]">
      <div className={ACTIONS.rows}>
        <div role="group" aria-label="Video actions" className="flex min-w-0 items-center gap-2">
          <ButtonGroup seam="overlap" aria-label="Rating" className="shrink-0">
            <Toggle label="Like" icon={ThumbsUp} on={rating === 1} act={() => mark({ rating: rating === 1 ? 0 : 1 })} />
            <Toggle label="Dislike" icon={ThumbsDown} on={rating === -1} act={() => mark({ rating: rating === -1 ? 0 : -1 })} />
          </ButtonGroup>
          <Toggle word label="Save" icon={Bookmark} on={saved} act={() => mark({ saved: !saved })} />
          <Toggle word label="Watched" icon={CircleCheckBig} on={watched} act={() => mark({ watched: !watched })} />
          <Tooltip label={site}>
            {/* A link gets none of the room a finger needs by itself, as the buttons beside it do. */}
            <Button variant="outline" size="sm" className="shrink-0 [@media(pointer:coarse)]:min-h-11 [@media(pointer:coarse)]:min-w-11" asChild>
              <a href={siteAddress(video.id)} target="_blank" rel="noreferrer" aria-label={site}>
                <ExternalLink aria-hidden="true" />
                <span className={ACTIONS.word}>{site}</span>
              </a>
            </Button>
          </Tooltip>
        </div>
        {children}
      </div>
    </div>
  );
}

/** Whether the video is worth the time, in one look, and the way to the reasons. */
function Verdict({ video, show }: { video: Video; show: (tab: TabId, from: 'elsewhere') => void }) {
  if (video.score === null) return null;
  return (
    <Panel inset="none" className={cn('grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-4 gap-y-3 p-4', WIDE.verdict)}>
      <ScoreRing card={video} size="lg" className="[grid-area:ring] [@container_page_(min-width:36rem)]:self-start" />
      <div className={cn('-ml-2 flex min-w-0 [grid-area:changes]', WIDE.reasons)}>
        <div className="flex flex-wrap items-center gap-x-1">
          <Button variant="ghost" size="xs" onClick={() => show('score', 'elsewhere')}>
            Why this score
          </Button>
          <ScoreChanges card={video} className="mr-3 empty:hidden" />
        </div>
        {video.claims.length > 0 && (
          <Button variant="ghost" size="xs" className="gap-2" onClick={() => show('claims', 'elsewhere')}>
            Claims <ClaimCounts claims={video.claims} />
          </Button>
        )}
      </div>
      {video.verdict && <p className="text-pretty text-base leading-relaxed text-t-primary [grid-area:verdict]">{video.verdict}</p>}
    </Panel>
  );
}

/** Why there is no score, or no newer one, and what the user can do. */
function Unscored({ video, refetch }: { video: Video; refetch: () => unknown }) {
  const { data: status } = useStatus();
  const wait = useWait(video);
  if (video.scoring) return <Scoring />;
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
  return (
    <Panel tone={failed ? 'danger' : 'default'} className="flex flex-wrap items-center justify-between gap-3 text-sm">
      <p>{failed ? `Couldn’t score this video: ${failed}` : (wait ?? 'Not scored yet')}</p>
      {!video.asked && <ScoreNow video={video} refetch={refetch} />}
    </Panel>
  );
}

function Translation({ video, spoken, refetch }: { video: Video; spoken: Spoken; refetch: () => unknown }) {
  const { data: status } = useStatus();
  if (video.subtitleStatus === 'failed') {
    const again = () => void api.translate(video.id).then(refetch, (error: unknown) => toast({ title: 'Couldn’t start the translation.', description: why(error), variant: 'destructive' }));
    return <ReadFailed what="Couldn’t translate this video." why={video.subtitleError ?? undefined} onRetry={again} />;
  }
  if (!isUntranslated(video)) return null;
  const now = isTranslating(video);
  const reason = !status ? '' : status.ready ? (accountPause(status) ?? '') : ': no scoring model is selected.';
  const lines = spoken.lines ?? [];
  const percent = lines.length > 0 ? Math.floor((lines.filter((line) => line.en).length / lines.length) * 100) : 0;
  const from = video.language ? ` from ${language(video.language)}` : '';
  return (
    <div className="flex items-center gap-2 text-sm text-t-secondary">
      {now ? <ProgressRing value={percent > 0 ? percent : undefined} size="xs" label="Translation" /> : <ICON.queued aria-hidden="true" className="mx-0.5 size-4 shrink-0 text-t-tertiary" />}
      <p role="status">{now ? `Translating${from}…` : `Waiting to translate${from}${reason}`}</p>
      {now && percent > 0 && <span className="tabular-nums text-t-tertiary">{percent}%</span>}
    </div>
  );
}

function Title({ video }: { video: Video }) {
  const title = titleOf(video);
  const { creatorReputation: reputation, creatorScored } = video;
  const scored = reputation !== null && creatorScored ? `Creator reputation ${Math.round(reputation)} from ${count(creatorScored, 'scored video')}` : null;
  return (
    <header className="flex flex-col gap-1.5">
      <h1 className="text-pretty text-xl font-semibold leading-snug text-t-primary">{title}</h1>
      {video.title && video.title !== title && (
        <p lang={video.language ?? undefined} className="text-sm text-t-tertiary">
          {video.title}
        </p>
      )}
      <div className="flex min-w-0 items-center gap-2 text-sm text-t-secondary">
        <CreatorLink card={video} className="font-medium" />
        {scored && (
          <Tooltip label={scored}>
            <span role="img" aria-label={scored} className={cn('flex shrink-0 items-center gap-1 font-medium tabular-nums', level(reputation!))}>
              <ICON.reputation aria-hidden="true" className="size-4" />
              {Math.round(reputation!)}
            </span>
          </Tooltip>
        )}
      </div>
      <DetailList label="Video details" className="text-sm text-t-tertiary">
        <Facts card={video} />
        {video.topic && (
          <Detail icon={ICON.topic}>
            <span className="truncate">{video.topic}</span>
          </Detail>
        )}
      </DetailList>
    </header>
  );
}

/** Offered after an update of Atelier, for which the page itself waits. */
function Reload({ className }: { className?: string }) {
  const outdated = useSyncExternalStore(onOutdated, isOutdated, () => false);
  if (!outdated) return null;
  return (
    <Button size="sm" className={className} onClick={() => window.location.reload()}>
      Reload
    </Button>
  );
}

interface VideoPageProps {
  /** The address of the video, also while another page is open. */
  params: URLSearchParams;
  /** The video fills the window and can be brought down. */
  phone: boolean;
  /** Another page is open, and the video plays over it. */
  mini: boolean;
  /** Neither here nor there: the page below is seen, too. */
  moving: boolean;
  /** Atelier is a small window over other apps, with the image alone. */
  floats: boolean;
  onMoving: (moving: boolean) => void;
  onAddress: ChangeAddress;
  /** Opens the video of another address in place of this one. */
  onShow: (search: string) => void;
  /** Told the address of the video that is open. */
  onOpen: (search: string) => void;
  /** Told once the video has started, so that nothing else is loaded before it. */
  onStarted: () => void;
  onMinimise: () => void;
  /** Opens the videos in place of the page below, or null where they are that page. */
  onVideos: (() => void) | null;
  onExpand: () => void;
  onRoom: (room: number) => void;
  onClose: () => void;
}

export function VideoPage({ params, phone, mini, moving, floats, onMoving, onAddress, onShow, onOpen, onStarted, onMinimise, onVideos, onExpand, onRoom, onClose }: VideoPageProps) {
  const id = params.get('id') ?? '';
  const from = params.get('t');
  const { data, error, loaded, refetch } = useSynced(id ? `sift:video:${id}` : null, about('videos'), () => api.video(id), null);
  const { marks, mark } = useMarks(data, refetch);
  const known = useMemo(() => data && { ...data, claims: inOrder(data.claims) }, [data]);
  const video = useMemo(() => known && { ...known, ...marks }, [known, marks]);
  const [player] = useState(() => new Player());
  const [full, setFull] = useState(false);
  const theater = useSyncExternalStore(player.subscribe, () => player.state().theater, () => false);
  const spoken = useCaptions(video);
  const next = useNext(id);
  const panel = usePanel(params, onAddress);
  const tabs = useTab(params, onAddress);
  const [stage, setStage] = useState<HTMLDivElement | null>(null);
  const measureLayout = usePlayerLayout(stage, theater, panel.open, full);
  const main = useRef<HTMLElement>(null);
  const scroller = useRef<HTMLDivElement>(null);

  // An update of Atelier waits for the video, unless it was put aside.
  const stopped = usePlayer(player, (state) => state.paused);
  const holds = !mini || !stopped;
  useEffect(() => (holds ? holdReload() : undefined), [holds]);

  const sheet = useSheet({ on: phone, mini, full, onMoving, onMinimise, onExpand, onRoom });
  const away = mini && !moving;
  useFloatingWindow(player, floats);

  useTitle(video ? titleOf(video) : 'Sift');
  useEffect(() => onOpen(params.toString()), [params, onOpen]);

  const waits = usePlayer(player, (state) => state.phase === 'loading');
  useEffect(() => {
    if (!waits) onStarted();
  }, [waits, onStarted]);
  // Without an image there is nothing to keep.
  const failure = usePlayer(player, (state) => state.failure);
  const broken = !id || (error !== null && !data) || (failure !== null && !(data && hasSubstitute(data, failure)));
  useEffect(() => {
    if (mini && broken) onClose();
  }, [mini, broken, onClose]);

  const opened = data?.id ?? null;
  const drawn = usePlayer(player, (state) => state.drawn);
  useVideoTransition(scroller, id, phone, mini || moving || floats || full, broken, opened === id, drawn);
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

  // On a phone the panel begins where the player ends.
  useEffect(() => {
    if (!stage) return;
    const sized = new ResizeObserver(() => main.current?.style.setProperty('--player-height', `${stage.offsetHeight}px`));
    sized.observe(stage);
    return () => sized.disconnect();
  }, [stage]);

  const following1 = next[0]?.id ?? null;
  useEffect(() => {
    if (!following1 || !opened) return;
    const timer = setTimeout(() => prepare(following1), NEXT_AFTER);
    return () => clearTimeout(timer);
  }, [following1, opened]);

  const goNext = useCallback(() => {
    if (following1) onShow(new URLSearchParams({ id: following1 }).toString());
  }, [following1, onShow]);
  const save = useCallback(() => {
    if (!video) return;
    void mark({ saved: !video.saved });
    player.say(video.saved ? 'Removed from saved' : 'Saved');
  }, [video, mark, player]);
  const play = useCallback(
    (at: number) => {
      player.seek(at);
      player.play();
      // On a phone the player is always in view, and the list keeps its place.
      const [seen, all] = [stage?.getBoundingClientRect(), scroller.current?.getBoundingClientRect()];
      if (seen && all && seen.top < all.top - 1) scroller.current?.scrollTo({ top: 0, behavior: motionAllowed() ? 'smooth' : 'auto' });
    },
    [player, stage],
  );

  const page = (
    <Frame
      bar={!phone}
      back={<BackLink href="/sift" />}
      sections={<SectionLinks />}
      search={<SearchVideos />}
      end={
        <>
          <Reload />
          <Status />
        </>
      }
    >
      <main ref={main} onClickCapture={measureLayout} className="relative flex min-h-0 flex-1">
        <div ref={scroller} className="min-h-0 min-w-0 flex-1 overflow-y-auto">
          <div
            ref={setStage}
            className={cn('sticky top-0 bg-black', !phone && 'lg:static', full ? 'z-50' : 'z-20')}
            style={{ '--stage-height': theater ? 'calc(100dvh - 11.5rem)' : 'min(60dvh, 100vw)' } as React.CSSProperties}
          >
            <div className={cn('mx-auto w-full', !theater && 'lg:max-w-[--page-width] lg:[--stage-height:none]')} style={{ '--page-width': PAGE_WIDTH } as React.CSSProperties}>
              <VideoPlayer player={player} video={video} spoken={spoken} onNext={following1 ? goNext : null} onSave={save} onFull={setFull} floats={floats} sheet={phone ? { ...sheet, mini, moving, close: onClose, toVideos: onVideos } : null} />
            </div>
          </div>
          {error && !video ? (
            <ReadFailed className="m-4" what="Couldn’t load this video." why={error.message} onRetry={refetch} />
          ) : !video ? (
            loaded || !id ? <ReadFailed className="m-4" what="Couldn’t load this video." why="The address has no video." /> : <Loading />
          ) : (
            <div data-video-details="" className={cn('[container:page/inline-size]', away && 'invisible')}>
              <div className={cn('mx-auto flex w-full max-w-[--page-width] flex-col gap-6 px-4 py-5', WIDE.grid)} style={{ '--page-width': PAGE_WIDTH } as React.CSSProperties}>
                <div className={cn('contents min-w-0', WIDE.column)}>
                  <div className="order-1 flex flex-col gap-4">
                    {phone && <Reload className="self-start" />}
                    <Title video={video} />
                    <Actions video={video} mark={mark}>
                      <PanelButtons {...panel} className={ACTIONS.fill} />
                    </Actions>
                    <Unscored video={video} refetch={refetch} />
                    <Translation video={video} spoken={spoken} refetch={refetch} />
                    <Verdict video={video} show={tabs.show} />
                  </div>
                  <div className="order-2 min-w-0 empty:hidden">
                    <VideoTabs {...tabs} video={video} player={player} onSeek={play} />
                  </div>
                </div>
                <div className={cn('contents min-w-0', WIDE.column)}>
                  {next.length > 0 && (
                    <Part title="Up next" className="order-3">
                      <div className="flex flex-col gap-4">
                        {next.map((card) => (
                          <VideoRow key={card.id} card={card} />
                        ))}
                      </div>
                    </Part>
                  )}
                </div>
              </div>
            </div>
          )}
        </div>
        {video && (
          <SidePanel {...panel} hidden={away}>
            {{
              chat: <VideoChats player={player} video={video} takeFocus={panel.takeFocus} />,
              transcript: <Transcript player={player} video={video} spoken={spoken} refetch={refetch} />,
            }}
          </SidePanel>
        )}
      </main>
    </Frame>
  );
  return (
    <div ref={sheet.setRoot} data-testid="video-sheet" className={cn(phone ? 'fixed inset-x-0 bottom-[var(--keyboard-inset,0px)] top-0 z-40' : 'contents', floats && 'invisible !z-[101] !transform-none ![clip-path:none]')}>
      {page}
    </div>
  );
}

/** Two columns where the page itself has room for them, which an open panel changes. */
const WIDE = {
  grid: '[@container_page_(min-width:48rem)]:grid [@container_page_(min-width:48rem)]:grid-cols-[minmax(0,1fr)_20rem] [@container_page_(min-width:48rem)]:items-start [@container_page_(min-width:48rem)]:gap-x-10',
  column: '[@container_page_(min-width:48rem)]:flex [@container_page_(min-width:48rem)]:flex-col [@container_page_(min-width:48rem)]:gap-6',
  /** The ways to the reasons: a line each on a phone. */
  reasons: 'flex-col items-start [@container_page_(min-width:36rem)]:flex-row [@container_page_(min-width:36rem)]:flex-wrap [@container_page_(min-width:36rem)]:items-center [@container_page_(min-width:36rem)]:gap-x-1',
  /** On a phone the verdict has the whole width, below the score. */
  verdict: "[grid-template-areas:'ring_changes'_'verdict_verdict'] [@container_page_(min-width:36rem)]:[grid-template-areas:'ring_verdict'_'ring_changes']",
};

/** The buttons below the title measure the room they have themselves, which beside Up next is less than the page's. */
const ACTIONS = {
  rows: 'flex flex-col gap-2 [@container_actions_(min-width:34rem)]:flex-row',
  fill: 'flex-1 [@container_actions_(min-width:34rem)]:flex-none',
  word: 'hidden [@container_actions_(min-width:46rem)]:inline',
};

/** As wide as the player may be so that its controls and the title are seen without scrolling. */
const PAGE_WIDTH = 'max(60rem, calc((100dvh - 13.5rem) * 16 / 9))';
