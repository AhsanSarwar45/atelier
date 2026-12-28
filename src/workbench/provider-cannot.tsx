import type { Provider } from '@/workbench/protocol';
import { whyProviderCannot, type Ability } from '@/workbench/provider-list';
import { useProviders } from '@/workbench/providers';

/** The provider's own sentence about something it cannot do. Draws nothing for what it can do. */
export function ProviderCannot({ provider, ability, className = '' }: { provider: Provider; ability: Ability; className?: string }) {
  const why = whyProviderCannot(useProviders(), provider, ability);
  if (!why) return null;
  return (
    <p className={`text-xs text-muted-foreground ${className}`} data-testid={`provider-cannot-${ability}`}>
      {why}
    </p>
  );
}
