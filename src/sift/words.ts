/** Sift's names for things, and how it writes times, ages and counts. */
import type { Card, SegmentAction, Settings, SiftStatus, Site } from '@/sift/api';

export const SITE: Record<Site, string> = { youtube: 'YouTube', bilibili: 'Bilibili', rutube: 'RuTube' };

/** The criteria in the order the settings and the score list them. */
export const CRITERIA: Record<string, string> = {
  reasoning: 'Reasoning',
  firsthand: 'First-hand',
  sources: 'Sources',
  research: 'Research',
  flow: 'Script and flow',
  insight: 'Insight',
  recency: 'Recency',
  creator: 'Creators you rated',
  calm: 'Calm tone',
  visuals: 'Visuals',
  title: 'Accurate title',
  ai: 'AI-written script',
  relevance: 'Off topic',
  music: 'Loud music',
  effects: 'Sound effects',
};

export const AI_USE: Record<string, string> = {
  assisted: 'AI-assisted script',
  partly_verbatim: 'Partly AI-written script',
  verbatim: 'AI-written script',
  script: 'AI-written script',
};
export const CLAIM_KIND: Record<string, string> = { fact: 'Fact', analysis: 'Analysis', prediction: 'Prediction' };
export const SUPPORT: Record<string, string> = { strong: 'Well supported', partial: 'Partly supported', none: 'Not supported' };
export const CHECKED: Record<string, string> = { confirmed: 'Confirmed', partly: 'Partly true', disputed: 'Disputed', false: 'False', unverified: 'Unverified' };
export const SOURCE_TYPE: Record<string, string> = {
  data: 'Data',
  document: 'Original document',
  peer_reviewed: 'Peer-reviewed study',
  estimate: 'Estimate with published method',
  first_hand: 'First-hand account',
  statement: 'Statement',
  not_peer_reviewed: 'Study without peer review',
  estimate_no_method: 'Estimate without published method',
  rating: 'Rating or index',
  report: 'Report',
  opinion: 'Opinion',
  unnamed: 'Unnamed source',
};
export const SHOWS: Record<string, string> = { supports: 'Supports the claim', partly: 'Partly supports the claim', contradicts: 'Contradicts the claim', context: 'Context' };
export const USED_FOR: Record<string, string> = { facts: 'Facts', analysis: 'Analysis', both: 'Facts and analysis' };
export const SEGMENT: Record<string, string> = {
  sponsor: 'Sponsor',
  selfpromo: 'Self-promotion',
  interaction: 'Interaction reminder',
  intro: 'Intro',
  outro: 'Outro and credits',
  preview: 'Preview or recap',
  filler: 'Tangent or joke',
  music_offtopic: 'Non-music section',
};
export const SEGMENT_ACTION: Record<SegmentAction, string> = { skip: 'Skip', show: 'Show', off: 'Off' };
const DOWNLOAD: Record<string, string> = {
  'yt-dlp': 'yt-dlp',
  quickjs: 'QuickJS',
  'atelier-speech': 'Speech program',
  recognition: 'Speech recognition model',
  english: 'English speech recognition model',
  voice: 'English voice model',
  separation: 'Voice separation model',
  tagging: 'Sound recognition model',
};

/** `partly_verbatim` as words, for a value without a name of its own. */
const plain = (value: string): string => value.charAt(0).toUpperCase() + value.slice(1).replace(/_/g, ' ');
export const named = (names: Record<string, string>, value: string | null | undefined): string => (value ? (names[value] ?? plain(value)) : '');
export const downloadName = (item: string | undefined): string => (item ? (DOWNLOAD[item] ?? item) : 'files');

/** `1 video`, `3 videos`, `12,345 videos`. */
export const count = (many: number, one: string, more = `${one}s`): string => `${many.toLocaleString('en')} ${many === 1 ? one : more}`;

const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
export const views = (many: number): string => `${compact.format(many)} views`;

/** `9:05`, `1:02:05`. */
export function clock(seconds: number): string {
  const all = Math.max(0, Math.floor(seconds));
  const [hours, minutes, rest] = [Math.floor(all / 3600), Math.floor(all / 60) % 60, String(all % 60).padStart(2, '0')];
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${rest}` : `${minutes}:${rest}`;
}

const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });
/** `today`, `5 days ago`, `3 months ago`. */
export function age(date: string, now = Date.now()): string {
  const days = Math.max(0, Math.floor((now - Date.parse(date)) / 86_400_000));
  if (days <= 30) return relative.format(-days, 'day');
  return days < 365 ? relative.format(-Math.floor(days / 30.4), 'month') : relative.format(-Math.floor(days / 365.25), 'year');
}

/** `27 Dec 2026`. */
export const day = (date: string): string => new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric' }).format(new Date(date));

/** `14:50`, or with the date when that is not today. */
export function moment(date: string, now = new Date()): string {
  const at = new Date(date);
  const today = at.toDateString() === now.toDateString();
  return new Intl.DateTimeFormat('en-GB', { ...(!today && { day: 'numeric', month: 'short' }), hour: '2-digit', minute: '2-digit' }).format(at);
}

/** A size as the settings state it. */
export function size(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  return bytes >= 1e6 ? `${Math.round(bytes / 1e6)} MB` : `${Math.ceil(bytes / 1e3)} KB`;
}

/** `+12`, `−5`, with a real minus sign. */
export const signed = (points: number): string => {
  const whole = Math.round(points);
  return whole < 0 ? `−${-whole}` : `+${whole}`;
};

export const language = (code: string): string => {
  try {
    return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code;
  } catch {
    return code;
  }
};

export const titleOf = (video: Pick<Card, 'title' | 'titleEn' | 'id'>): string => video.titleEn || video.title || video.id;

/** Why the account does nothing right now, as the end of a sentence; null while it works. */
export function accountPause({ notice }: SiftStatus): string | null {
  const until = notice?.until ? ` until ${moment(notice.until)}` : '';
  switch (notice?.kind) {
    case 'usageLimit':
      return `${until}: the account reached its usage limit.`;
    case 'weeklyShare':
      return `${until}: Sift reached its weekly usage limit.`;
    case 'stopLevel':
      return `${until}: the account reached its stop level.`;
    case 'signedOut':
      return ': the account is signed out.';
    case 'offline':
      return ': the AI provider cannot be reached.';
    default:
      return null;
  }
}

/** Why nothing is scored right now, for the badge and the pages; null while work goes on. */
export function pauseReason(status: SiftStatus): string | null {
  const pause = accountPause(status);
  if (pause) return `Scoring is paused${pause}`;
  return status.paused && status.ready ? 'Scoring is paused in Settings.' : null;
}

/** The site of a link without a title. */
export function hostOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, '');
  } catch {
    return url;
  }
}

/** The page of a video on the site it comes from. */
export function siteAddress(id: string, at = 0): string {
  const own = id.slice(3);
  const from = Math.floor(at) > 0 ? `t=${Math.floor(at)}` : '';
  if (id.startsWith('bl:')) return `https://www.bilibili.com/video/${own}${from && `?${from}`}`;
  if (id.startsWith('rt:')) return `https://rutube.ru/video/${own}/${from && `?${from}`}`;
  return `https://www.youtube.com/watch?v=${own}${from && `&${from}s`}`;
}

export const usageShare = (usage: Settings['usage']): string | null =>
  typeof usage.weeklyPercent === 'number' ? `about ${usage.weeklyPercent < 10 ? Number(usage.weeklyPercent.toFixed(1)) : Math.round(usage.weeklyPercent)}% of the weekly limit` : null;
