/** The search and the filters of a list, in the second bar. */
'use client';

import { useEffect, useRef, useState } from 'react';

import { Search } from 'lucide-react';

import { Input } from '@/components/ui/input';
import { Pick, type Choice } from '@/sift/fields';
import { useTopics } from '@/sift/live';

/** The search waits this long for the next letter. */
const PAUSE = 180;
const SELECT = 'h-8 w-auto shrink-0 gap-2 sm:w-auto';

export function SearchField({ label, value, onChange }: { label: string; value: string; onChange: (text: string) => void }) {
  const [typed, setTyped] = useState(value);
  const sent = useRef(value);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    // Changed from outside: Back, or the filters were cleared.
    if (value === sent.current) return;
    sent.current = value;
    setTyped(value);
  }, [value]);
  useEffect(() => {
    if (typed === sent.current) return;
    const wait = setTimeout(() => {
      sent.current = typed;
      onChange(typed);
    }, PAUSE);
    return () => clearTimeout(wait);
  }, [typed, onChange]);
  useEffect(() => {
    const focus = (event: KeyboardEvent) => {
      const at = event.target as HTMLElement;
      if (event.key !== '/' || event.ctrlKey || event.metaKey || event.altKey || at.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(at.tagName)) return;
      event.preventDefault();
      box.current?.focus();
    };
    document.addEventListener('keydown', focus);
    return () => document.removeEventListener('keydown', focus);
  }, []);
  return (
    <Input
      ref={box}
      type="search"
      aria-label={label}
      placeholder={label}
      value={typed}
      onChange={(event) => setTyped(event.target.value)}
      start={<Search aria-hidden="true" />}
      containerClassName="w-44 shrink-0 sm:w-56"
      className="h-8"
    />
  );
}

const AGES: Choice[] = [
  { value: '7', label: 'Past week' },
  { value: '31', label: 'Past month' },
  { value: '183', label: 'Past 6 months' },
  { value: '366', label: 'Past year' },
];

export function TopicPick({ value, onChange }: { value: string; onChange: (topic: string) => void }) {
  const { data: topics } = useTopics();
  // Until the topics are known, the chosen one would be shown as a number.
  if (!topics || topics.length === 0) return null;
  return <Pick label="Topic" none="All topics" value={value || null} choices={topics.map((topic) => ({ value: String(topic.id), label: topic.name }))} onChange={(next) => onChange(next ?? '')} className={SELECT} />;
}

export const AgePick = ({ value, onChange }: { value: string; onChange: (days: string) => void }) => (
  <Pick label="Published" none="Any date" value={value || null} choices={AGES} onChange={(next) => onChange(next ?? '')} className={SELECT} />
);

const STATUSES: Choice[] = [
  { value: 'scored', label: 'Scored' },
  { value: 'queued', label: 'Queued' },
  { value: 'failed', label: 'Failed' },
  { value: 'notQueued', label: 'Not queued' },
];

export const StatusPick = ({ value, onChange }: { value: string; onChange: (status: string) => void }) => (
  <Pick label="Status" none="Any status" value={value || null} choices={STATUSES} onChange={(next) => onChange(next ?? '')} className={SELECT} />
);

export const SortPick = ({ value, choices, onChange }: { value: string; choices: Choice[]; onChange: (sort: string) => void }) => (
  <Pick label="Sort" value={value || choices[0].value} choices={choices} onChange={(next) => onChange(next === choices[0].value ? '' : (next ?? ''))} className={SELECT} />
);
