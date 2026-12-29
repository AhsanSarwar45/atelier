/** Links from one settings page to the others that affect the same thing. */
import Link from 'next/link';

import { SettingIcon } from '@/components/settings/setting-icon';

export interface RelatedLink {
  label: string;
  /** The page or setting whose icon it has, when the label is not its name. */
  icon?: string;
  href: string;
}

export function RelatedLinks({ links }: { links: readonly RelatedLink[] }) {
  if (links.length === 0) return null;
  return (
    <nav aria-label="Related settings" data-testid="related-settings" className="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
      <span className="text-t-muted">Related</span>
      {links.map(({ label, icon, href }) => (
        <Link key={href} href={href} className="inline-flex items-center gap-1.5 py-1 text-info underline-offset-4 hover:underline">
          <SettingIcon name={icon ?? label} className="text-current" />
          {label}
        </Link>
      ))}
    </nav>
  );
}
