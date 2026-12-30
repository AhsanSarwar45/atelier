/**
 * Plays one video after another.
 *
 * It owns the media element, so nothing that is drawn around it can interrupt
 * playback. What changes now and then is its state; the moment of playback has
 * a clock of its own, because it changes with every frame.
 */
'use client';

import { useSyncExternalStore } from 'react';


import type { PlaybackClock } from '@/components/ui/seek-bar';
import { manifestUrl, savePosition, type SegmentAction, type Video } from '@/sift/api';
import { choices, choose, type Choices } from '@/sift/player/choices';

import type shaka from 'shaka-player/dist/shaka-player.dash-es2021';

export interface Segment {
  category: string;
  start: number;
  end: number;
  action: SegmentAction;
}

export interface Failure {
  code: 'refused' | 'unreadable' | 'offline' | 'unavailable' | 'unsupported' | 'stopped' | 'unknown';
  message: string;
}

export interface PlayerState extends Omit<Choices, 'bandwidth'> {
  phase: 'loading' | 'ready' | 'failed';
  failure: Failure | null;
  paused: boolean;
  ended: boolean;
  /** Playback waits for data. */
  waiting: boolean;
  /** The first frame is there. */
  drawn: boolean;
  total: number;
  muted: boolean;
  /** Of the image in full screen, from 0 to 1. Not kept, or a video would be dark for no visible reason. */
  brightness: number;
  /** Only the sound is loaded. */
  listening: boolean;
  /** The video has an English voice besides its own. */
  dubbed: boolean;
  /** The qualities there are, best first, and the one that plays. */
  heights: number[];
  height: number;
  /** The segment that plays now and can be skipped. */
  segment: Segment | null;
  /** The one that was just skipped. */
  skipped: Segment | null;
  /** Says what a key just did. */
  said: { text: string; turn: number } | null;
}

/** The usual heights of a 16:9 picture. */
const QUALITIES = [144, 240, 360, 480, 720, 1080, 1440, 2160, 4320];
/** The quality of a track, such as 1080, also for a picture that is wider, upright or a few lines short, as 848 × 476. */
function qualityOf({ width, height }: { width: number | null; height: number | null }): number {
  if (!width || !height) return height ?? 0;
  const lines = Math.max(Math.min(width, height), (Math.max(width, height) * 9) / 16);
  return QUALITIES.reduce((best, one) => (Math.abs(one - lines) < Math.abs(best - lines) ? one : best));
}

type Shaka = typeof shaka;
let library: Promise<Shaka> | undefined;
/** The program that plays the streams. It is loaded on the page of a video only. */
export function loadLibrary(): Promise<Shaka> {
  library ??= import('shaka-player/dist/shaka-player.dash-es2021').then(
    ({ default: loaded }) => {
      loaded.polyfill.installAll();
      return loaded;
    },
    (reason: unknown) => {
      library = undefined;
      throw reason;
    },
  );
  return library;
}

const RETRY = { baseDelay: 500, backoffFactor: 2, fuzzFactor: 0.3, timeout: 60_000, stallTimeout: 45_000, connectionTimeout: 60_000 };
export const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];
const SLOWEST = 0.25;
const FASTEST = 4;
/** Playback never starts closer to the end than this, as a share of the whole. */
const NEARLY_ALL = 0.95;
/** The server marks a video as watched from here on. */
const WATCHED = 0.9;
/** How often the position is saved, and what has to change for it. */
const SAVE_EVERY = 10_000;
const SAVE_FROM = 3;
/** The end of a segment is played rather than skipped again. */
const SEGMENT_END = 0.4;
const UNDO_FOR = 5000;
const SAY_FOR = 900;
/** How near to a gap, in seconds, playback steps over it. */
const GAP_WHILE_PLAYING = 0.1;
const GAP_WHILE_WAITING = 1;
/** Playback that waited this long is reported. */
const PATIENCE = 60_000;

/** The brightness that shows the image as it was made. It lies in the middle, so that both ways change something: the screen's own light is not the page's to change. */
const MADE = 0.5;
const DARKEST = 0.1;
const BRIGHTEST = 1.6;
/** How many times as bright as it was made the image is shown. */
export const lightOf = (brightness: number): number => (brightness < MADE ? DARKEST + (brightness / MADE) * (1 - DARKEST) : 1 + ((brightness - MADE) / (1 - MADE)) * (BRIGHTEST - 1));

/** The volume after Unmute when it was at nothing. */
const HEARD = 0.5;

const steps = (value: number): number => Math.round(value * 20) / 20;

interface Answered {
  error?: string;
  code?: string;
}

export class Player {
  private readonly listeners = new Set<() => void>();
  private readonly ticks = new Set<() => void>();
  private now: PlayerState;
  private video: Video | null = null;
  private place: HTMLElement | null = null;
  private media: HTMLMediaElement | null = null;
  private events = new AbortController();
  private shaka: shaka.Player | null = null;
  /** Counts the loads, so that an older one stops when a newer begins. */
  private turn = 0;
  /** Where playback is while the element cannot say so. */
  private from = 0;
  /** The user wants playback, whether or not it is possible right now. */
  private wanted = true;
  private lastSpeed = 1.5;
  private segments: Segment[] = [];
  /** The segments the user went back to. */
  private kept = new Set<Segment>();
  private saved = 0;
  private savedAt = 0;
  private watched = false;
  private dragging = false;
  private trouble: Failure | null = null;
  private frame = 0;
  private timers: Record<string, ReturnType<typeof setTimeout>> = {};
  /** Called once when almost all of the video was played. */
  onWatched: () => void = () => {};

  constructor() {
    const { bandwidth: _, ...chosen } = choices();
    this.now = {
      ...chosen, phase: 'loading', failure: null, paused: false, ended: false, waiting: true, drawn: false, total: 0, muted: false, brightness: MADE, listening: false,
      dubbed: false, heights: [], height: 0, segment: null, skipped: null, said: null,
    };
    if (chosen.speed !== 1) this.lastSpeed = chosen.speed;
  }

  /* What it tells the page */

  readonly state = (): PlayerState => this.now;
  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  readonly clock: PlaybackClock = {
    subscribe: (listener) => {
      this.ticks.add(listener);
      return () => this.ticks.delete(listener);
    },
    at: () => this.at(),
    loaded: () => {
      const { media } = this;
      if (!media || !this.ready) return 0;
      const at = media.currentTime;
      for (let one = 0; one < media.buffered.length; one += 1) {
        if (media.buffered.start(one) <= at + 0.1 && media.buffered.end(one) >= at) return media.buffered.end(one);
      }
      return at;
    },
  };

  private set(change: Partial<PlayerState>): void {
    const names = Object.keys(change) as (keyof PlayerState)[];
    if (names.every((name) => Object.is(this.now[name], change[name]))) return;
    this.now = { ...this.now, ...change };
    this.listeners.forEach((listener) => listener());
  }

  private after(name: string, wait: number, act: () => void): void {
    clearTimeout(this.timers[name]);
    this.timers[name] = setTimeout(act, wait);
  }

  /** Shows shortly what a key did. */
  say(text: string): void {
    this.set({ said: { text, turn: (this.now.said?.turn ?? 0) + 1 } });
    this.after('said', SAY_FOR, () => this.set({ said: null }));
  }

  private get ready(): boolean {
    return this.now.phase === 'ready';
  }

  at(): number {
    return this.ready && this.media ? this.media.currentTime : this.from;
  }

  /* Loading */

  /** Gives the media element its place on the page. */
  readonly attach = (place: HTMLElement | null): void => {
    this.place = place;
    if (place && this.media) place.replaceChildren(this.media);
    else if (place && this.video) void this.load(this.from);
  };

  /** Plays `video`, from `at` or from where the user left it. */
  open(video: Video, at: number | null): void {
    this.save();
    const total = video.duration ?? 0;
    const left = video.position !== null && (total <= 0 || video.position < total * NEARLY_ALL) ? video.position : 0;
    const start = at ?? left;
    this.video = video;
    this.segments = [];
    this.kept.clear();
    this.watched = false;
    this.wanted = true;
    this.set({ total, dubbed: video.subtitleStatus !== null, segment: null, skipped: null, drawn: false });
    if (at === null && start > 0) this.say(`Resumed at ${Math.floor(start / 60)}:${String(Math.floor(start % 60)).padStart(2, '0')}`);
    void this.load(start);
  }

  /** Loads the video again where playback stopped. */
  retry(): void {
    this.wanted = true;
    void this.load(this.at());
  }

  private async load(start: number): Promise<void> {
    const { video, place } = this;
    this.from = start;
    if (!video || !place) return;
    this.turn += 1;
    const { turn } = this;
    const here = () => turn === this.turn;
    this.saved = start;
    this.trouble = null;
    clearTimeout(this.timers.retry);
    this.set({ phase: 'loading', failure: null, ended: false, paused: !this.wanted });
    this.wait(true);
    const media = this.element(place);
    try {
      const loaded = await loadLibrary();
      if (!here()) return;
      if (!loaded.Player.isBrowserSupported()) throw new Error('This browser can’t play the video.');
      const player = this.shaka ?? (await this.connect(loaded, media));
      if (!here()) return;
      const { quality, voice, listening } = this.now;
      player.configure({ preferredAudio: this.voices(voice), manifest: { disableVideo: listening }, abr: { enabled: !quality, restrictions: { maxHeight: quality || Infinity } } });
      await player.load(manifestUrl(video.id), start, 'application/dash+xml');
      if (!here()) return;
      player.configure('abr.restrictions.maxHeight', Infinity);
    } catch (reason) {
      if (here()) this.notLoaded(reason);
      return;
    }
    clearTimeout(this.timers.unreachable);
    // The user may have gone elsewhere meanwhile.
    if (Math.abs(this.from - start) > 0.5) media.currentTime = this.from;
    media.playbackRate = this.now.speed;
    this.set({ phase: 'ready', total: Number.isFinite(media.duration) ? media.duration : this.now.total });
    this.tracks();
    this.wait(this.shaka?.isBuffering() ?? false);
    if (this.wanted) this.begin();
    this.tick();
  }

  /** The element that plays, made anew only when sound follows image or the other way round. */
  private element(place: HTMLElement): HTMLMediaElement {
    const kind = this.now.listening ? 'audio' : 'video';
    let { media } = this;
    if (media?.localName !== kind) {
      this.discard();
      media = document.createElement(kind);
      this.media = media;
      this.events = new AbortController();
      this.listenTo(media, this.events.signal);
      place.replaceChildren(media);
    }
    const { speed, volume, muted } = this.now;
    Object.assign(media, { preload: 'auto', playsInline: true, disableRemotePlayback: true, preservesPitch: true, defaultPlaybackRate: speed, volume, muted });
    return media;
  }

  private discard(): void {
    this.events.abort();
    void this.shaka?.destroy();
    this.shaka = null;
    this.media?.pause();
    this.media?.remove();
    this.media = null;
  }

  private async connect(loaded: Shaka, media: HTMLMediaElement): Promise<shaka.Player> {
    const player = new loaded.Player();
    this.shaka = player;
    player.configure({
      preferredVideo: ['vp9', 'vp09', 'avc1'].map((codec) => ({ codec })),
      manifest: { retryParameters: { ...RETRY, maxAttempts: 1 } },
      // Playback waits for what is missing. It never jumps over it.
      streaming: { bufferingGoal: 45, bufferBehind: 90, rebufferingGoal: 0.3, stallSkip: 0, retryParameters: { ...RETRY, maxAttempts: 5 }, failureCallback: (_error: shaka.util.Error) => {} },
      abr: { restrictToElementSize: true, defaultBandwidthEstimate: choices().bandwidth, advanced: { minTotalBytes: 64e3 } },
    });
    const { signal } = this.events;
    const on = (name: string, act: (event: Event) => void) => player.addEventListener(name, (event) => !signal.aborted && act(event as unknown as Event));
    on('error', (event) => {
      const { detail } = event as CustomEvent<shaka.util.Error>;
      if (detail.severity === loaded.util.Error.Severity.CRITICAL) this.interrupted(detail);
    });
    on('buffering', () => this.ready && this.wait(player.isBuffering()));
    on('segmentappended', () => {
      this.trouble = null;
    });
    ['adaptation', 'variantchanged', 'trackschanged'].forEach((name) => on(name, () => this.tracks()));
    await player.attach(media);
    return player;
  }

  private listenTo(media: HTMLMediaElement, signal: AbortSignal): void {
    const on = (names: string, act: () => void) => names.split(' ').forEach((name) => media.addEventListener(name, act, { signal }));
    on('loadeddata', () => this.set({ drawn: true }));
    on('play', () => this.ready && this.set({ paused: false, ended: false }));
    // Sites round the length of a part up, so it ends with up to a second
    // without media. Playback goes on to that gap and steps over it from
    // there, or from where it stops before it: a browser stops earlier the
    // faster it plays.
    const gap = (distance: number) => this.shaka?.configure('streaming.gapDetectionThreshold', distance);
    on('playing', () => gap(GAP_WHILE_PLAYING));
    on('waiting', () => gap(GAP_WHILE_WAITING));
    on('playing', () => {
      this.wait(false);
      this.set({ paused: false, ended: false });
      this.run();
    });
    on('pause', () => {
      if (!this.ready || media.ended) return;
      this.wanted = false;
      this.set({ paused: true });
      this.save();
      this.tick();
    });
    on('waiting', () => this.ready && this.wait(true));
    on('seeking', () => {
      if (this.ready) this.wait(true);
      this.tick();
    });
    on('seeked canplay', () => {
      this.wait(!this.ready || (this.shaka?.isBuffering() ?? false));
      this.tick();
    });
    on('timeupdate progress', () => this.tick());
    on('durationchange', () => Number.isFinite(media.duration) && media.duration > 0 && this.set({ total: media.duration }));
    // It is 0 while playback waits for data.
    on('ratechange', () => this.ready && media.playbackRate > 0 && this.set({ speed: media.playbackRate }));
    on('ended', () => {
      this.wanted = false;
      this.wait(false);
      this.set({ ended: true, paused: true });
      this.save();
    });
  }

  private begin(): void {
    this.media?.play().catch((reason: unknown) => {
      // The browser wants a click first.
      if ((reason as Error).name !== 'NotAllowedError') return;
      this.wanted = false;
      this.set({ paused: true });
    });
  }

  /* What goes wrong */

  private wait(waiting: boolean): void {
    this.set({ waiting });
    if (!waiting) {
      clearTimeout(this.timers.patience);
      this.timers.patience = undefined as never;
    } else if (!this.timers.patience) {
      this.after('patience', PATIENCE, () => this.fail(this.trouble ?? { code: 'stopped', message: 'The video stopped loading.' }));
    }
    if (waiting && this.trouble && this.ready) this.after('starved', 8000, () => this.now.waiting && this.trouble && this.fail(this.trouble));
  }

  private fail(failure: Failure): void {
    this.from = this.at();
    this.turn += 1;
    clearTimeout(this.timers.patience);
    this.timers.patience = undefined as never;
    this.set({ phase: 'failed', failure, waiting: false, paused: true });
    void this.shaka?.unload();
  }

  /** What the server said about a request that failed, or null when it said nothing. */
  private answered(error: shaka.util.Error): Failure | null {
    try {
      const { error: message, code } = JSON.parse(String(error.data[2])) as Answered;
      if (!message || code === 'sift_disabled') return null;
      return { message, code: (['refused', 'unreadable', 'offline', 'unavailable'] as const).find((one) => one === code) ?? 'unknown' };
    } catch {
      return null;
    }
  }

  private notLoaded(reason: unknown): void {
    const error = reason as shaka.util.Error;
    // Another load took its place, or the page was left.
    if (error.code === 7000 || error.code === 7003) return;
    if (reason instanceof Error || error.category !== 1) {
      this.fail({ code: 'unsupported', message: reason instanceof Error ? reason.message : `The browser can’t play this video (error ${error.code}).` });
      return;
    }
    const failure = this.answered(error);
    if (failure) this.fail(failure);
    // Atelier starts again, as after an update.
    else this.after('unreachable', 1500, () => void this.load(this.from));
  }

  /** A piece of the video could not be loaded, though the server and Shaka tried several times. */
  private interrupted(error: shaka.util.Error): void {
    if (error.code === 7000) return;
    if (error.category !== 1) {
      this.fail({ code: 'unknown', message: `The browser can’t play this video (error ${error.code}).` });
      return;
    }
    const failure = this.answered(error);
    if (failure && String(error.data[0]).includes('/english/') && this.now.voice === 'english') {
      this.say('English audio is not available');
      this.useVoice('original');
    }
    this.trouble = failure;
    if (this.now.waiting) this.wait(true);
    // What is loaded goes on playing until then.
    this.after('retry', failure ? 3000 : 1000, () => this.shaka?.retryStreaming(0));
  }

  /* The moment of playback */

  /** Follows playback frame by frame while the page is visible. */
  private run(): void {
    cancelAnimationFrame(this.frame);
    const next = () => {
      this.tick();
      if (this.media && !this.media.paused && !this.media.ended) this.frame = requestAnimationFrame(next);
    };
    this.frame = requestAnimationFrame(next);
  }

  private tick(): void {
    this.ticks.forEach((listener) => listener());
    const { media } = this;
    if (!this.ready || !media || media.paused || media.seeking) return;
    const at = media.currentTime;
    if (!this.dragging) this.passSegments(at);
    if (!this.watched && this.now.total > 0 && at >= this.now.total * WATCHED) {
      this.save(true);
      this.watched = true;
      this.onWatched();
    } else if (performance.now() - this.savedAt > SAVE_EVERY) {
      this.savedAt = performance.now();
      this.save();
      const bandwidth = this.shaka?.getStats().estimatedBandwidth;
      if (bandwidth) choose({ bandwidth: Math.round(bandwidth) });
    }
  }

  /** Saves where playback is. */
  readonly save = (always = false): void => {
    const at = this.at();
    if (!this.video || this.watched || (!always && Math.abs(at - this.saved) <= SAVE_FROM)) return;
    this.saved = at;
    savePosition(this.video.id, at);
  };

  /* Segments */

  setSegments(segments: Segment[]): void {
    this.segments = segments;
    this.kept.clear();
  }

  private passSegments(at: number): void {
    const inside = this.segments.find((one) => at >= one.start - 0.05 && at < one.end - SEGMENT_END && !this.kept.has(one)) ?? null;
    if (inside?.action === 'skip') this.leave(inside);
    else this.set({ segment: inside });
  }

  /** Goes to the end of a segment, and of every one that goes on from there. */
  private leave(segment: Segment): void {
    let { end } = segment;
    this.segments.forEach((one) => {
      if ((one.action === 'skip' || one === segment) && one.start <= end + 0.3 && one.end > end) end = one.end;
    });
    this.seek(end);
    this.set({ segment: null, skipped: { ...segment, end } });
    this.after('undo', UNDO_FOR, () => this.set({ skipped: null }));
  }

  /** Does what the note about a segment offers: skips it, or plays the skipped one. */
  readonly actOnSegment = (): void => {
    const { segment, skipped } = this.now;
    if (segment) this.leave(segment);
    else if (skipped) {
      this.segments.filter((one) => one.start < skipped.end && one.end > skipped.start).forEach((one) => this.kept.add(one));
      this.set({ skipped: null });
      this.seek(skipped.start);
    }
  };

  /* What the user does */

  readonly toggle = (): void => (this.now.paused ? this.play() : this.pause());
  readonly play = (): void => {
    this.wanted = true;
    this.set({ paused: false });
    if (this.ready) this.begin();
  };
  readonly pause = (): void => {
    this.wanted = false;
    this.set({ paused: true });
    this.media?.pause();
  };

  readonly seek = (to: number): void => {
    const at = Math.max(0, Math.min(to, Math.max(0, this.now.total - 0.3)));
    this.from = at;
    if (this.ready && this.media) this.media.currentTime = at;
    this.set({ ended: false });
    this.tick();
  };
  readonly skip = (seconds: number): void => {
    this.seek(this.at() + seconds);
    this.say(`${seconds < 0 ? '−' : '+'}${Math.abs(seconds)} s`);
  };
  /** Moves one frame while playback is paused. */
  readonly step = (frames: number): void => {
    if (this.now.paused) this.seek(this.at() + frames / 30);
  };
  readonly drag = (dragging: boolean): void => {
    this.dragging = dragging;
  };

  readonly setSpeed = (speed: number): void => {
    const next = Math.max(SLOWEST, Math.min(FASTEST, steps(speed)));
    if (next !== 1) this.lastSpeed = next;
    if (this.media) {
      this.media.defaultPlaybackRate = next;
      this.media.playbackRate = next;
    }
    this.set({ speed: next });
    choose({ speed: next });
  };
  /** Normal speed, and back to the last other one. */
  readonly toggleSpeed = (): void => this.setSpeed(this.now.speed === 1 ? this.lastSpeed : 1);

  readonly setVolume = (volume: number): void => {
    const next = Math.max(0, Math.min(1, steps(volume)));
    if (next === this.now.volume && !this.now.muted) return;
    if (this.media) Object.assign(this.media, { volume: next, muted: false });
    this.set({ volume: next, muted: false });
    choose({ volume: next });
  };
  readonly toggleMuted = (): void => {
    if (this.now.volume === 0) return this.setVolume(HEARD);
    const muted = !this.now.muted;
    if (this.media) this.media.muted = muted;
    this.set({ muted });
  };
  readonly setBrightness = (brightness: number): void => this.set({ brightness: Math.max(0, Math.min(1, steps(brightness))) });

  readonly setCaptions = (shown: boolean, foreign: boolean): void => {
    const change = foreign ? { foreignCaptions: shown } : { captions: shown };
    this.set(change);
    choose(change);
  };
  readonly setSpokenCaptions = (spokenCaptions: boolean): void => {
    this.set({ spokenCaptions });
    choose({ spokenCaptions });
  };
  readonly setClaims = (claims: boolean): void => {
    this.set({ claims });
    choose({ claims });
  };
  readonly setTheater = (theater: boolean): void => {
    this.set({ theater });
    choose({ theater });
  };

  /** Changes between image with sound and sound alone, at the same moment. */
  readonly setListening = (listening: boolean): void => {
    if (listening === this.now.listening) return;
    const at = this.at();
    this.wanted = !this.now.paused;
    this.set({ listening, drawn: false, heights: [], height: 0 });
    void this.load(at);
    // A phone lets an element play only when that begins with a touch.
    if (this.wanted) this.media?.play().catch(() => {});
  };

  /* Qualities and voices */

  /** What to look for among the sounds of a video, best first. */
  private voices(voice: Choices['voice']): { language?: string; role: string }[] {
    return voice === 'english' ? [{ language: 'en', role: 'dub' }, { role: 'main' }] : [{ role: 'main' }];
  }

  private tracks(): void {
    if (!this.shaka || !this.ready) return;
    const all = this.shaka.getVideoTracks();
    const heights = Array.from(new Set(all.map(qualityOf))).filter((height) => height > 0).sort((a, b) => b - a);
    const active = all.find((track) => track.active);
    const same = heights.join() === this.now.heights.join();
    this.set({
      heights: same ? this.now.heights : heights,
      height: active ? qualityOf(active) : 0,
      dubbed: this.shaka.getAudioTracks().some((track) => track.roles.includes('dub')),
    });
  }

  readonly setQuality = (quality: number): void => {
    this.set({ quality });
    choose({ quality });
    if (!this.shaka || !this.ready) return;
    this.shaka.configure('abr.enabled', !quality);
    if (!quality) return;
    const all = this.shaka.getVideoTracks().sort((a, b) => qualityOf(b) - qualityOf(a) || b.bandwidth - a.bandwidth);
    const track = all.find((one) => qualityOf(one) <= quality) ?? all.at(-1);
    if (track && !track.active) this.shaka.selectVideoTrack(track, true, 1);
  };

  private useVoice(voice: Choices['voice']): void {
    this.set({ voice });
    if (!this.shaka || !this.ready) return;
    const track = this.shaka.getAudioTracks().find((one) => one.roles.includes('dub') === (voice === 'english'));
    if (track && !track.active) this.shaka.selectAudioTrack(track, 0.2);
  }
  readonly setVoice = (voice: Choices['voice']): void => {
    this.useVoice(voice);
    choose({ voice });
  };

  /** The size of the video, and where its image is in the window. */
  image(): { width: number; height: number; box?: { x: number; y: number; width: number; height: number } } {
    const { media } = this;
    if (!(media instanceof HTMLVideoElement) || !media.videoWidth) return { width: 0, height: 0 };
    const { videoWidth: width, videoHeight: height } = media;
    const place = media.getBoundingClientRect();
    const scale = Math.min(place.width / width, place.height / height);
    const [wide, high] = [width * scale, height * scale];
    const box = { x: place.x + (place.width - wide) / 2, y: place.y + (place.height - high) / 2, width: wide, height: high };
    return { width, height, box: { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(wide), height: Math.round(high) } };
  }

  canFloat(): boolean {
    return typeof document !== 'undefined' && document.pictureInPictureEnabled === true;
  }
  /** Picture-in-picture, and back. */
  readonly float = (): void => {
    if (document.pictureInPictureElement) void document.exitPictureInPicture();
    else if (this.media instanceof HTMLVideoElement && this.canFloat()) void this.media.requestPictureInPicture().catch(() => {});
  };

  /** Ends playback for good. */
  readonly close = (): void => {
    this.save();
    this.turn += 1;
    cancelAnimationFrame(this.frame);
    Object.values(this.timers).forEach(clearTimeout);
    this.timers = {};
    this.discard();
    this.video = null;
    this.from = 0;
  };
}

/** A part of the player's state, drawn again only when it changes. */
export function usePlayer<T>(player: Player, part: (state: PlayerState) => T): T {
  const read = () => part(player.state());
  return useSyncExternalStore(player.subscribe, read, read);
}

/** Something about the moment of playback, drawn again only when it changes. */
export function useMoment<T extends string | number | boolean | null>(player: Player, part: (at: number) => T): T {
  const read = () => part(player.at());
  return useSyncExternalStore(player.clock.subscribe, read, read);
}
