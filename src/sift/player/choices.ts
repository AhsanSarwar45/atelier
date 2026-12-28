/** What the user chose in the player, kept by the browser for every video. */
export interface Choices {
  speed: number;
  volume: number;
  /** The highest number of lines of the image, or 0 for the best that loads in time. */
  quality: number;
  voice: 'english' | 'original';
  captions: boolean;
  /** Captions of a video in a language the user does not understand. */
  foreignCaptions: boolean;
  /** Such captions as they were spoken, not translated. */
  spokenCaptions: boolean;
  /** Each claim is shown on the video when it is made. */
  claims: boolean;
  theater: boolean;
  /** The language of the transcript of a translated video. */
  transcript: 'english' | 'original' | 'both';
  /** Bits per second, as last measured. */
  bandwidth: number;
}

const KEY = 'sift.player';
const FIRST: Choices = { speed: 1, volume: 1, quality: 0, voice: 'english', captions: false, foreignCaptions: true, spokenCaptions: false, claims: true, theater: false, transcript: 'english', bandwidth: 8e6 };

export function choices(): Choices {
  try {
    return { ...FIRST, ...(JSON.parse(localStorage.getItem(KEY) ?? '{}') as Partial<Choices>) };
  } catch {
    return FIRST;
  }
}

export function choose(change: Partial<Choices>): void {
  try {
    localStorage.setItem(KEY, JSON.stringify({ ...choices(), ...change }));
  } catch {
    // Without storage a choice lasts as long as the page.
  }
}
