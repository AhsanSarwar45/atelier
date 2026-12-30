/** What an enabled Sift answers. No page of Atelier outside Sift loads this file. */
import { request } from '@/lib/api';
import { apiUrl } from '@/lib/api-base';
import { ask } from '@/sift/ask';
import type { Offer } from '@/sift/switch';

const HERE = '/api/sift/';
/** The import reads and writes everything the old app has. */
const IMPORT = 10 * 60_000;

export type Site = 'youtube' | 'bilibili' | 'rutube';
/** The sites that have accounts. The videos of the others are open to everyone. */
export type AccountSite = Exclude<Site, 'rutube'>;
export type Status = 'scored' | 'queued' | 'failed' | 'notQueued';

/** What a list shows of a video. */
export interface Card {
  id: string;
  site: Site;
  title: string | null;
  titleEn: string | null;
  language: string | null;
  channel: string | null;
  creator: string | null;
  duration: number | null;
  published: string | null;
  views: number | null;
  thumb: string | null;
  topic: string | null;
  subject: string | null;
  status: Status;
  error: string | null;
  score: number | null;
  scoring: boolean;
  rating: -1 | 0 | 1;
  saved: boolean;
  watched: boolean;
  position: number | null;
  subtitleStatus: string | null;
  claimsChecked: boolean;
  verdict: string | null;
  summary: string | null;
  aiUse: string | null;
  aiConfidence: number | null;
  /** What moved the score, by criterion. */
  points?: Record<string, number>;
  own?: { id: string; text: string; points: number; note?: string }[];
}

/** A page that the web check opened or found for a claim. */
export interface Evidence {
  title: string | null;
  url: string;
  type: string;
  /** What it says about the claim. */
  shows: string;
  /** What makes it a primary source. */
  basis: string;
  /** A primary source that was opened. Nothing else decides a claim. */
  primary: boolean;
}

export interface Claim {
  claim: string;
  at: number | null;
  kind: string | null;
  support: string | null;
  note: string | null;
  /** Absent until the claim is checked on the web. */
  check?: { verdict: string; finding: string | null; links: Evidence[] } | null;
}

export interface Chapter {
  at: number;
  name: string;
  summary: string | null;
  /** How much of what the user asked for it has, 0 to 100. */
  worth: number | null;
}

export interface Source {
  name: string;
  type: string | null;
  interest: string | null;
  used_for: string | null;
  /** The data, document or study that it passes on. */
  origin?: string | null;
  primary: boolean;
  note: string | null;
}

export interface SoundReport {
  music: number | null;
  effects: number | null;
  clips: { at: number; seconds?: number; added?: number; effects?: number[] | number; musicDb?: number | null }[];
  /** How much of the time has added music or effects, 0 to 1. */
  added?: number | null;
  /** How far the music lies below the voice. */
  musicDb?: number | null;
  perMinute?: number | null;
}

/** Everything the page of a video shows. */
export interface Video extends Card {
  claims: Claim[];
  chapters: Chapter[];
  parts: { name?: string | null; duration: number }[];
  sources: Source[];
  soundReport: SoundReport | null;
  subtitleError: string | null;
  transcriptSource: string | null;
  asked: boolean;
  rescoreError: string | null;
  creatorReputation: number | null;
  creatorScored: number | null;
  stance: string | null;
  stanceNote: string | null;
  reasoningNote: string | null;
  presentation: string | null;
  speaker: string | null;
  aiEvidence: { quote: string; quote_en?: string; note?: string; why?: string }[];
  stockPhrases: { density: number; found: Record<string, number> } | null;
  /** How much of the transcript was read, in percent. */
  read: number | null;
  criteria: { name: string; points: number; level: number | null }[];
  scoredBy: { provider: string | null; model: string | null; effort: string | null; date: string | null } | null;
}

export interface Creator {
  key: string;
  name: string | null;
  site: Site;
  scored: number;
  reputation: number | null;
  rating: number;
  aiScripts: number;
  best: number | null;
  /** In the list of creators: their best videos. */
  videos?: Pick<Card, 'id' | 'site' | 'thumb'>[];
}

export interface Topic {
  id: number;
  name: string;
  notes: string;
  enabled: boolean;
  searched: string | null;
  error: string | null;
  searching: boolean;
  subjects: { name: string; phrases: { site: Site; text: string; kind: string; runs: number }[] }[];
  videos: Record<Status, number>;
}

export interface SiftStatus {
  install: {
    state: 'downloading' | 'failed' | 'ready' | 'needs';
    item?: string;
    bytes?: number;
    total?: number;
    percent?: number;
    reason?: string;
    missing?: { name: string; without: string }[];
  };
  ytDlp: string | null;
  sources: Record<Site, { state: string; retryAt: string | null }>;
  /** Why the AI work waits, and until when. */
  notice: { kind: 'usageLimit' | 'stopLevel' | 'signedOut' | 'offline' | 'weeklyShare'; until: string | null; provider: string | null; profile: string | null } | null;
  scoring: { id: string; title: string | null }[];
  queued: number;
  scored: number;
  failed: number;
  /** A model for scoring was chosen. */
  ready: boolean;
  paused: boolean;
  /** Where the chats about videos are. */
  project: { id: string; path: string };
}

export interface Agent {
  provider: string | null;
  profile: string | null;
  model: string | null;
  effort: string | null;
}

export type Part = 'scoring' | 'sorting' | 'translation';
export type SegmentAction = 'skip' | 'show' | 'off';

export interface Settings {
  ai: Record<Part, Agent & { offered: Offer[]; used: Agent | null }>;
  paused: boolean;
  dailyLimit: number;
  searchMinutes: number;
  languages: string[];
  criteria: Record<string, { low: number; high: number }>;
  defaults: Record<string, { low: number; high: number }>;
  segments: Record<string, SegmentAction>;
  backgroundTranslation: boolean;
  notifications: { enabled: boolean; from: number; perDay: number };
  usage: { limitPercent: number; known?: boolean; weeklyPercent?: number | null; videos?: number; until?: string | null };
  custom: { id: string; text: string; points: number }[];
  knownLanguages: string[];
}

export interface CaptionLine {
  start: number;
  end: number;
  text: string;
  en?: string | null;
}

export interface VideoChat {
  id: string;
  projectId: string;
  projectPath: string;
  title: string | null;
  provider: string;
  state: string;
  created: string;
}

export interface Page<T> {
  total: number;
  items: T[];
}

export type Query = Record<string, string | number | null | undefined>;

const query = (values: Query): string =>
  new URLSearchParams(Object.entries(values).flatMap(([name, value]) => (value === null || value === undefined || value === '' ? [] : [[name, String(value)]]))).toString();

const one = (id: string): string => `${HERE}videos/${encodeURIComponent(id)}`;
/** The address of a video's streams, relative to which everything it plays is loaded. */
export const manifestUrl = (id: string): string => apiUrl(`${one(id)}/manifest`);

export const api = {
  status: () => ask<SiftStatus>('GET', `${HERE}status`),
  settings: () => ask<Settings>('GET', `${HERE}settings`),
  change: (settings: object) => ask<Settings>('PUT', `${HERE}settings`, settings),
  videos: (wanted: Query, signal?: AbortSignal) => ask<Page<Card>>('GET', `${HERE}videos?${query(wanted)}`, undefined, signal),
  video: (id: string) => ask<Video>('GET', one(id)),
  mark: (id: string, marks: { rating?: number; saved?: boolean; watched?: boolean }) => ask<Card>('PATCH', one(id), marks),
  scoreNow: (id: string) => ask<unknown>('POST', `${one(id)}/score`, {}),
  prepare: (id: string, wanted: { opened?: boolean; at?: number; english?: boolean } = {}) => ask<unknown>('POST', `${one(id)}/prepare`, wanted),
  translate: (id: string) => ask<unknown>('POST', `${one(id)}/translate`, {}),
  captions: (id: string, signal?: AbortSignal) => ask<{ language: string | null; source: string | null; lines: CaptionLine[] }>('GET', `${one(id)}/captions`, undefined, signal),
  segments: (id: string) => ask<{ category: string; start: number; end: number; action: SegmentAction }[]>('GET', `${one(id)}/segments`),
  chats: (id: string) => ask<VideoChat[]>('GET', `${one(id)}/chats`),
  startChat: (id: string, message: object) => ask<{ id: string }>('POST', `${one(id)}/chats`, message),
  sendToChat: (id: string, chat: string, message: object) => ask<unknown>('POST', `${one(id)}/chats/${chat}`, message),
  creators: (wanted: Query) => ask<Page<Creator> & { average: number | null }>('GET', `${HERE}creators?${query(wanted)}`),
  creator: (key: string) => ask<Omit<Creator, 'videos'> & { average: number | null; videos: Page<Card> }>('GET', `${HERE}creators/${encodeURIComponent(key)}`),
  topics: () => ask<Topic[]>('GET', `${HERE}topics`),
  addTopic: (topic: { name: string; notes: string }) => ask<Topic>('POST', `${HERE}topics`, topic),
  changeTopic: (id: number, topic: { name?: string; notes?: string; enabled?: boolean }) => ask<Topic>('PUT', `${HERE}topics/${id}`, topic),
  deleteTopic: (id: number) => ask<unknown>('DELETE', `${HERE}topics/${id}`),
  search: () => ask<unknown>('POST', `${HERE}search`, {}),
  accounts: () => ask<Record<AccountSite, { added: boolean; warning: string }>>('GET', `${HERE}accounts`),
  addAccount: (site: AccountSite, cookies: string) => ask<unknown>('PUT', `${HERE}accounts/${site}`, { cookies }),
  deleteAccount: (site: AccountSite) => ask<unknown>('DELETE', `${HERE}accounts/${site}`),
  addCriterion: (criterion: { text: string; points: number }) => ask<unknown>('POST', `${HERE}criteria`, criterion),
  changeCriterion: (id: string, criterion: { points: number }) => ask<unknown>('PUT', `${HERE}criteria/${id}`, criterion),
  deleteCriterion: (id: string) => ask<unknown>('DELETE', `${HERE}criteria/${id}`),
  importOld: () => ask<{ youtube: number; bilibili: number; topics: number }>('POST', `${HERE}import`, {}, undefined, IMPORT),
};

/** Keeps where playback is, also while the page is being closed. */
export function savePosition(id: string, seconds: number): void {
  void request(`${one(id)}/position`, {
    method: 'POST',
    keepalive: true,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ seconds }),
  }).catch(() => {});
}
