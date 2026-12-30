'use client';

import type { CSSProperties, ReactNode } from 'react';

import { UserRound } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { Provider } from '@/workbench/protocol';
import { useProvider, useProviderName } from '@/workbench/providers';

/**
 * An icon the server sent, in the colour of the text around it.
 *
 * The drawing is only a mask over a filled box, so what the server sent is
 * never markup of this page. An icon not known yet takes the same room.
 */
export function SentIcon({ svg, label, className }: { svg: string | null | undefined; label: string; className?: string }) {
  // As an image, a drawing must name its namespace.
  const drawing = svg && !svg.includes('xmlns=') ? svg.replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"') : svg;
  return (
    <svg
      viewBox="0 0 24 24"
      role="img"
      aria-label={label}
      className={cn('size-4 shrink-0', drawing && 'bg-current [mask:var(--sent-icon)_center/contain_no-repeat]', className)}
      style={drawing ? ({ '--sent-icon': `url("data:image/svg+xml,${encodeURIComponent(drawing)}")` } as CSSProperties) : undefined}
    />
  );
}

export function ProviderIcon({ provider, label, className }: { provider: Provider; label?: string; className?: string }) {
  const known = useProvider(provider);
  const name = useProviderName(provider);
  return <SentIcon svg={known?.icon} label={label ?? name} className={className} />;
}

/** The name of a provider, for where a hook cannot go. */
export function ProviderName({ provider }: { provider: Provider }) {
  return <>{useProviderName(provider)}</>;
}

export function ProviderBadge({ provider, model, icon, className }: { provider: Provider; model?: string | null; icon?: ReactNode; className?: string }) {
  const known = useProvider(provider);
  const name = useProviderName(provider);
  return (
    <Tooltip label={`Coding agent — ${name}`}>
      <Badge
        appearance="light"
        size="sm"
        shape="circle"
        hue={known?.hue}
        className={cn('shrink-0', className)}
        data-testid="session-provider"
        data-provider={provider}
      >
        {icon ?? <ProviderIcon provider={provider} className="size-3" />}
        <span>{known?.badge === 'model' && model ? model.split('::').at(-1) : name}</span>
      </Badge>
    </Tooltip>
  );
}

/**
 * Which account a chat is running on, beside the agent it is running.
 *
 * Drawn only for a chat started on a named account: a chat on the account the
 * computer itself is signed in with is the ordinary case, and a badge saying
 * so on every chat would be a word that never varies (bw-5ihw.7).
 */
export function ProfileBadge({ name, provider, className }: { name: string; provider: Provider; className?: string }) {
  const by = useProviderName(provider);
  return (
    <Tooltip label={`Account — ${name} on ${by}`}>
      <Badge
        appearance="light"
        size="sm"
        shape="circle"
        className={cn('shrink-0 gap-1 bg-sky-500/10 text-sky-600 dark:text-sky-300', className)}
        data-testid="session-profile"
        data-profile={name}
      >
        <UserRound className="size-3" aria-hidden="true" />
        <span>{name}</span>
      </Badge>
    </Tooltip>
  );
}
