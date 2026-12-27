/**
 * How much a chat asks before it does things, in words, a colour and a shield.
 *
 * Which modes there are, what they are called and how much each still asks is
 * the provider's own answer (`modes` of `providers.list`). The colour and the
 * shield are read from how much it asks, so a mode can never be called one
 * thing and coloured as another.
 */
import { Shield, ShieldCheck, ShieldHalf, ShieldOff } from 'lucide-react';

import { inWords } from '@/workbench/in-words';
import type { ModeInfo, ProviderInfo } from '@/workbench/provider-list';

/** The chip's colours, as loud as the mode is dangerous. */
export type ModeTone = 'secondary' | 'info' | 'warning' | 'destructive';

const LOOKS: Record<ModeInfo['asks'], { tone: ModeTone; Mark: typeof Shield }> = {
  always: { tone: 'info', Mark: ShieldCheck },
  some: { tone: 'warning', Mark: ShieldHalf },
  never: { tone: 'destructive', Mark: ShieldOff },
  // Painting it as a warning would be a claim about a setting nothing has
  // read, and painting it as safe would be worse.
  'not-known': { tone: 'secondary', Mark: Shield },
};

/** A mode's name, colour and mark. One the provider did not describe gets its own word and a plain shield. */
export function modeWords(
  provider: Pick<ProviderInfo, 'modes' | 'startMode'> | undefined,
  mode: string | null,
): { label: string; tone: ModeTone; Mark: typeof Shield } | null {
  if (!mode) return null;
  const known = provider?.modes.find((entry) => entry.id === mode);
  const { tone, Mark } = LOOKS[known?.asks ?? 'not-known'];
  // The mode every chat starts in is no news, unless it never asks.
  const quiet = mode === provider?.startMode && known?.asks !== 'never';
  return { label: known?.label || inWords(mode), tone: quiet ? 'secondary' : tone, Mark };
}
