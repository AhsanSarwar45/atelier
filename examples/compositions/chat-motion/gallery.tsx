import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { Player, type PlayerRef } from '@remotion/player';
import { ChevronLeft, ChevronRight, ListVideo, Pause, Play, RotateCcw } from 'lucide-react';
import { createRoot } from 'react-dom/client';

import { Button } from '@/components/ui/button';

import { Scene, sections } from './scenes';

const count = sections.flatMap((section) => section.items).length;
const length = 125;
const groupSize = sections[0]!.items.length;
const groups = sections.map((s, i) => (
  <option key={s.name} value={i}>
    {s.name}
  </option>
));
const examples = sections.map((s, g) => (
  <optgroup label={s.name} key={s.name}>
    {s.items.map((text, i) => (
      <option key={text} value={g * groupSize + i}>
        {text}
      </option>
    ))}
  </optgroup>
));
function Gallery() {
  const player = useRef<PlayerRef>(null);
  const [index, setIndex] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [slow, setSlow] = useState(false);
  const [frame, setFrame] = useState(0);
  const [all, setAll] = useState(false);
  const [reduced, setReduced] = useState(() => matchMedia('(prefers-reduced-motion: reduce)').matches);
  const [width, setWidth] = useState(560);
  const stage = useRef<HTMLDivElement>(null);
  const group = Math.floor(index / groupSize);
  const seek = useCallback((at: number) => {
    player.current?.pause();
    player.current?.seekTo(at);
    setFrame(at);
  }, []);
  const start = useCallback(
    (at = 0) => {
      seek(at);
      if (!reduced) player.current?.play();
    },
    [seek, reduced],
  );
  function pick(next: number, tour = false) {
    setAll(tour);
    setIndex((next + count) % count);
    if (reduced) seek(length - 1);
    else start();
  }
  useEffect(() => {
    const area = stage.current!;
    const observer = new ResizeObserver(([box]) => {
      const { width: w, height: h } = box!.contentRect;
      setWidth(Math.min(600, Math.max(356, Math.round((288 * w) / Math.max(1, h)))));
    });
    observer.observe(area);
    const media = matchMedia('(prefers-reduced-motion: reduce)');
    const change = () => {
      setReduced(media.matches);
      setAll(false);
      seek(media.matches ? length - 1 : 0);
    };
    media.addEventListener('change', change);
    const hide = () => {
      if (document.hidden) player.current?.pause();
    };
    document.addEventListener('visibilitychange', hide);
    if (media.matches) seek(length - 1);
    return () => {
      observer.disconnect();
      media.removeEventListener('change', change);
      document.removeEventListener('visibilitychange', hide);
    };
  }, [seek]);
  useEffect(() => {
    const ref = player.current!;
    let advance: number | undefined;
    const onPlay = () => setPlaying(true),
      onPause = () => setPlaying(false);
    const update = ({ detail }: { detail: { frame: number } }) => setFrame(detail.frame);
    const end = () => {
      setPlaying(false);
      // Let the player finish pausing at the last frame before seeking.
      if (all && index < count - 1)
        advance = requestAnimationFrame(() => {
          setIndex(index + 1);
          start();
        });
      else setAll(false);
    };
    ref.addEventListener('play', onPlay);
    ref.addEventListener('pause', onPause);
    ref.addEventListener('frameupdate', update);
    ref.addEventListener('ended', end);
    return () => {
      if (advance !== undefined) cancelAnimationFrame(advance);
      ref.removeEventListener('play', onPlay);
      ref.removeEventListener('pause', onPause);
      ref.removeEventListener('frameupdate', update);
      ref.removeEventListener('ended', end);
    };
  }, [all, index, start]);
  const last = frame >= length - 1;
  const replay = () => {
    setAll(false);
    if (reduced) seek(last ? 0 : length - 1);
    else start();
  };
  const label = reduced ? (last ? 'Before' : 'After') : playing ? 'Pause' : last ? 'Replay' : frame ? 'Resume' : 'Play';
  const Go = playing ? Pause : last ? RotateCcw : Play;
  // Only the progress control needs the player's per-frame updates.
  const preview = useMemo(
    () => (
      <Player
        ref={player}
        component={Scene}
        compositionWidth={width}
        compositionHeight={288}
        durationInFrames={length}
        fps={60}
        inputProps={{ index }}
        playbackRate={slow ? 0.4 : 1}
        controls={false}
        initiallyMuted
        moveToBeginningWhenEnded={false}
        doubleClickToFullscreen={false}
        clickToPlay={false}
        style={{ width: '100%', maxHeight: '100%', aspectRatio: width + '/288' }}
      />
    ),
    [index, width, slow],
  );
  return (
    <main className="gallery" data-example={index + 1} data-frame={frame}>
      <header>
        <select aria-label="Group" value={group} onChange={(e) => pick(+e.target.value * groupSize)}>
          {groups}
        </select>
        <span className="tally">
          {index + 1} / {count}
        </span>
      </header>
      <nav>
        <Button aria-label="Previous" variant="ghost" size="icon" onClick={() => pick(index - 1)}>
          <ChevronLeft />
        </Button>
        <select aria-label="Example" value={index} onChange={(e) => pick(+e.target.value)}>
          {examples}
        </select>
        <Button aria-label="Next" variant="ghost" size="icon" onClick={() => pick(index + 1)}>
          <ChevronRight />
        </Button>
      </nav>
      <div className="stage" ref={stage} onClick={replay} title="Replay this interaction">
        {preview}
      </div>
      <footer>
        <Button
          className="transport"
          size="sm"
          onClick={() => (reduced ? replay() : playing ? player.current?.pause() : start(last ? 0 : frame))}
        >
          <Go />
          {label}
        </Button>
        <input
          type="range"
          aria-label="Timeline"
          min={0}
          max={length - 1}
          value={frame}
          onChange={(e) => {
            setAll(false);
            seek(+e.target.value);
          }}
        />
        {!reduced && (
          <>
            <Button
              size="sm"
              variant={slow ? 'secondary' : 'ghost'}
              aria-pressed={slow}
              aria-label="Slow motion"
              onClick={() => {
                setSlow(!slow);
                start();
              }}
            >
              {slow ? '0.4×' : 'Slow'}
            </Button>
            <Button
              size="sm"
              variant="outline"
              aria-pressed={all}
              onClick={() => {
                if (all) {
                  setAll(false);
                  player.current?.pause();
                } else pick(0, true);
              }}
            >
              <ListVideo />
              {all ? 'Stop tour' : 'Play all'}
            </Button>
          </>
        )}
      </footer>
    </main>
  );
}
createRoot(document.getElementById('root')!).render(<Gallery />);
