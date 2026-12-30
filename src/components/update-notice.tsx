"use client";

/**
 * How every update notice looks: Atelier's own, a provider CLI's and the
 * Android app's. A notice holds one or more offers, and each offer names its
 * version and what the user can do about it.
 */

import type { ComponentProps, ReactNode } from "react";

import Link from "next/link";

import { Download, X } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/notice";
import { Panel } from "@/components/ui/panel";

/**
 * The library's corner for a lasting notice: below anything that opens over
 * the screen rather than beside it, and pinned to both edges on a phone
 * (bw-81wt.33). Not a toast, which would time out, be swiped away and sit over
 * the dimming — this carries its own controls and progress, and stays until it
 * is answered.
 */
export function UpdateNotice({
  onDismiss,
  busy,
  children,
  ...props
}: { onDismiss: () => void; busy?: boolean; children: ReactNode; "data-testid": string }) {
  return (
    <Notice>
      <Panel tone="overlay" inset="none" className="border-success/30 p-4" {...props}>
        {/* The close control is a row item, not something floated over the
            words: a flex sibling cannot cover a heading that wraps. */}
        <div className="flex items-start gap-3">
          <Download className="size-5 shrink-0 text-success" aria-hidden="true" />
          <div className="min-w-0 flex-1 space-y-3">{children}</div>
          <Button
            variant="dim"
            mode="icon"
            size="xs"
            onClick={onDismiss}
            className="-mr-1 -mt-1 size-6 shrink-0"
            aria-label="Dismiss"
            disabled={busy}
          >
            <X className="size-3.5" />
          </Button>
        </div>
      </Panel>
    </Notice>
  );
}

/** A version breaks across lines only when it is longer than a line. */
const Version = ({ children }: { children: ReactNode }) => (
  <span className="inline-block max-w-full break-all tabular-nums">v{children}</span>
);

/** One version on offer. `children` stand between the versions and the actions: an error, or the progress. */
export function UpdateOffer({
  name,
  latest,
  running,
  actions,
  children,
}: {
  /** What the update is for. Atelier's own needs no name. */
  name?: string;
  latest: ReactNode;
  running?: ReactNode;
  actions: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="space-y-1">
      <p className="text-sm font-medium text-t-primary">
        {name ? `${name} update available: ` : "Update available: "}
        <Version>{latest}</Version>
      </p>
      {running != null && (
        <p className="text-xs text-t-muted">
          You&rsquo;re running <Version>{running}</Version>
        </p>
      )}
      {children}
      {/* Wraps rather than running off the edge when the controls will not sit
          on one phone-width line. */}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 pt-1">{actions}</div>
    </div>
  );
}

export function UpdateError({ children, ...props }: ComponentProps<"p">) {
  return (
    <p className="break-words text-xs text-danger" role="alert" {...props}>
      {children}
    </p>
  );
}

export function SkipVersion(props: ComponentProps<typeof Button>) {
  return (
    <Button mode="link" variant="dim" size="xs" {...props}>
      Skip this version
    </Button>
  );
}

export function UpdateDetails({ href }: { href: string }) {
  return (
    <Button asChild mode="link" variant="dim" underlined="solid" size="xs">
      <Link href={href}>Details</Link>
    </Button>
  );
}
