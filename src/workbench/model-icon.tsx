'use client';

import { Cpu } from 'lucide-react';

import { cn } from '@/lib/utils';
import { makerOf } from '@/workbench/model-names';
import type { Provider } from '@/workbench/protocol';
import { ProviderIcon, SentIcon } from '@/workbench/provider-icon';
import { useProvider, useProviderList } from '@/workbench/providers';

/**
 * The mark of who made a model.
 *
 * The maker is read from what the provider says of the model (`identity`), then
 * from its id. A provider whose badge is its own name runs its own models, so
 * its icon stands for a model nobody could place; anything else is a chip.
 */
export function ModelIcon({ model, identity, provider, className }: { model?: string | null; identity?: string | null; provider?: Provider | null; className?: string }) {
  const { makers } = useProviderList();
  const by = useProvider(provider);
  const maker = makerOf(makers, identity, model);
  if (maker) return <SentIcon svg={maker.icon} label={maker.name} className={className} />;
  if (provider && by?.badge === 'name') return <ProviderIcon provider={provider} className={className} />;
  return <Cpu className={cn('size-4 shrink-0', className)} aria-label="Model" role="img" />;
}
