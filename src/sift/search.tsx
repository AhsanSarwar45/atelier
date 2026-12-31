/** The search in Sift's top bar. */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';


import { Search } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Input } from '@/components/ui/input';
import { useRouter } from '@/hooks/use-router';
import { hrefOf } from '@/sift/address';

/** The search waits this long for the next letter. */
const PAUSE = 180;

export function SearchField({ label, value, onChange, live = true }: {
  label: string;
  value: string;
  onChange: (text: string) => void;
  /** Searches while the user types, and not only on Enter. */
  live?: boolean;
}) {
  const [typed, setTyped] = useState(value);
  const sent = useRef(value);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    // Changed from outside: Back, another section, or the filters were cleared.
    if (value === sent.current) return;
    sent.current = value;
    setTyped(value);
  }, [value]);
  const send = useCallback(
    (text: string) => {
      sent.current = text;
      onChange(text);
    },
    [onChange],
  );
  useEffect(() => {
    if (!live || typed === sent.current) return;
    const wait = setTimeout(() => send(typed), PAUSE);
    return () => clearTimeout(wait);
  }, [live, typed, send]);
  useEffect(() => {
    const focus = (event: KeyboardEvent) => {
      const at = event.target as HTMLElement;
      if (event.key !== '/' || event.ctrlKey || event.metaKey || event.altKey || at.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(at.tagName)) return;
      event.preventDefault();
      box.current?.focus();
      box.current?.select();
    };
    document.addEventListener('keydown', focus);
    return () => document.removeEventListener('keydown', focus);
  }, []);
  return (
    <Input
      ref={box}
      type="search"
      enterKeyHint="search"
      aria-label={label}
      placeholder={label}
      value={typed}
      onChange={(event) => setTyped(event.target.value)}
      onKeyDown={(event) => event.key === 'Enter' && typed !== (live ? sent.current : '') && send(typed)}
      start={<Search aria-hidden="true" />}
      end={
        typed ? undefined : (
          <Badge asChild variant="outline" size="sm" className="mr-1.5 hidden text-t-muted group-focus-within/search:hidden lg:[@media(pointer:fine)]:inline-flex">
            <kbd aria-hidden="true">/</kbd>
          </Badge>
        )
      }
      containerClassName="group/search"
      className="rounded-full border-transparent bg-surface-inset shadow-none hover:border-input"
    />
  );
}

/** On the page of a video, where Enter opens All videos. */
export function SearchVideos() {
  const router = useRouter();
  const search = useCallback((q: string) => router.push(hrefOf({ view: 'all', q })), [router]);
  return <SearchField label="Search videos" value="" onChange={search} live={false} />;
}
