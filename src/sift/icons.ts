/** One icon for each thing Sift shows in more than one place, so that it is recognised wherever it is. */
import {
  Award, BadgeDollarSign, BookOpenCheck, Bot, Calendar, Clapperboard, Flag, Hourglass, Image, Leaf, Lightbulb, ListChecks, Megaphone, Microscope, MicVocal,
  MousePointerClick, Music, Rewind, Route, Brain, Smile, Star, Tag, Target, ThumbsDown, ThumbsUp, Type, User, UserCheck, Volume2, type LucideIcon,
} from 'lucide-react';

export const ICON = {
  creator: User,
  date: Calendar,
  own: ListChecks,
  primary: BookOpenCheck,
  queued: Hourglass,
  reputation: Award,
  scored: Star,
  topic: Tag,
} satisfies Record<string, LucideIcon>;

const CRITERION: Record<string, LucideIcon> = {
  reasoning: Brain,
  firsthand: UserCheck,
  sources: ICON.primary,
  research: Microscope,
  flow: Route,
  insight: Lightbulb,
  recency: ICON.date,
  creator: ThumbsUp,
  calm: Leaf,
  visuals: Image,
  title: Type,
  ai: Bot,
  relevance: Target,
  music: Music,
  effects: Volume2,
};
/** The icon of a criterion; one of the user's own has the icon of `Your criteria`. */
export function criterionIcon(name: string, points = 0): LucideIcon {
  if (name === 'creator' && points < 0) return ThumbsDown;
  return Object.hasOwn(CRITERION, name) ? CRITERION[name] : ICON.own;
}

export const SEGMENT_ICON: Record<string, LucideIcon> = {
  sponsor: BadgeDollarSign,
  selfpromo: Megaphone,
  interaction: MousePointerClick,
  intro: Clapperboard,
  outro: Flag,
  preview: Rewind,
  filler: Smile,
  music_offtopic: MicVocal,
};
