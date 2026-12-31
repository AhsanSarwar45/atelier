/** What the server answers about one video, one creator and one topic. */
import type { Claim, Creator, Evidence, Topic, Video } from '@/sift/api';

export const evidence = (title: string, primary: boolean): Evidence => ({ title, url: `https://example.com/${encodeURIComponent(title)}`, type: 'data', shows: 'supports', basis: '', primary });

export const claim = (text: string, support: string, more: Partial<Claim> = {}): Claim => ({ claim: text, at: 1, kind: 'fact', support, note: 'Shown', ...more });

export const video: Video = {
  id: 'yt:layouts0001', site: 'youtube', title: 'The price of bread', titleEn: null, language: 'en', channel: 'Village Economics', creator: 'yt:UClayout',
  duration: 600, published: '2026-12-22', views: 12_400, thumb: null, topic: 'Economy', subject: null, status: 'scored', error: null, score: 71, scoring: false,
  rating: 0, saved: false, watched: false, position: null, subtitleStatus: null, claimsChecked: false, verdict: 'Worth it for the data.', summary: 'Prices rose.',
  aiUse: 'none', aiConfidence: 0, points: { sources: 10, reasoning: -4 }, own: [], chapters: [], parts: [], soundReport: null, subtitleError: null, transcriptSource: null,
  asked: false, rescoreError: null, creatorReputation: 79, creatorScored: 2, stance: null, stanceNote: null, reasoningNote: null, presentation: null, speaker: null,
  aiEvidence: [], stockPhrases: null, read: 100, criteria: [], scoredBy: null,
  claims: [claim('One', 'strong'), claim('Two', 'partial', { at: 20 }), claim('Three', 'partial', { at: 40 }), claim('Four', 'none', { at: 60 })],
  sources: [
    { name: 'Statistics office', type: 'document', used_for: 'facts', interest: 'Owned by the government', origin: null, primary: true, note: null },
    { name: 'Evening newspaper', type: 'report', used_for: 'both', interest: 'Owned by a publisher', origin: null, primary: false, note: null },
  ],
};

export const creator: Creator & { average: number } = { key: 'yt:UClayout', name: 'Village Economics', site: 'youtube', scored: 2, reputation: 79, rating: 0, aiScripts: 0, best: 71, average: 55 };

export const topic: Topic = {
  id: 1, name: 'Economy', notes: 'Prices and work', enabled: true, searched: '2026-12-30T10:00:00Z', error: null, searching: false,
  subjects: [{ name: 'Villages', phrases: [{ site: 'youtube', text: 'village shop day', kind: 'field', runs: 3 }] }],
  videos: { scored: 12, queued: 3, failed: 0, notQueued: 0 },
};
