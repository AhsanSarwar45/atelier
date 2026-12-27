/**
 * Ask for something in your own words: "the chat where we fixed the loader".
 *
 * An agent, on the provider and model chosen in Settings, searches and reads
 * through the source's own tools, then names what it found and why. The server
 * checks that everything it names is real before it is shown. The box takes
 * the same keys as a search in words: they are sent apart from the question,
 * and the server adds them to every search the agent makes, so it cannot name
 * anything outside them (bw-v10zq.1). The run streams one JSON object per
 * line; Stop, or closing the panel, ends it (server/src/search/agent.rs).
 */
'use client';

import { forwardRef, type ReactNode, useEffect, useRef, useState } from 'react';

import { CornerDownLeft, Sparkles, Square } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Row } from '@/components/ui/row';
import { Spinner } from '@/components/ui/spinner';
import * as api from '@/lib/api';
import { QueryBox } from '@/search/parts';
import type { AskSearch, Found } from '@/search/source';
import { type Grammar, split } from '@/search/syntax';
import { useModelName, useProviderName } from '@/workbench/providers';

export type AskEvent =
  | { type: 'started'; provider: string; model: string | null }
  | { type: 'step'; text: string }
  | { type: 'found'; item: Found }
  | { type: 'done'; dropped: number }
  | { type: 'failed'; error: string };

/** Longer than the longest limit Settings offers, so the server's own limit is what ends a run. */
const DEADLINE_MS = 20 * 60_000;

/** The steps kept on screen: enough to see it working, not a log. */
const STEPS_SHOWN = 6;

/** What a refusal said: the words alone, whether it came as text or as `{"error": …}`. */
function refusal(said: string): string {
  try {
    const read = JSON.parse(said) as { error?: unknown };
    if (typeof read.error === 'string') return read.error;
  } catch {
    // Said as plain words.
  }
  return said;
}

/** The JSON objects a streamed reply carries, one per line, however the bytes arrive. */
export async function* events(body: ReadableStream<Uint8Array>): AsyncGenerator<AskEvent> {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';
  for (;;) {
    const { done, value } = await reader.read();
    buffer += decoder.decode(value, { stream: !done });
    let end = buffer.indexOf('\n');
    while (end >= 0) {
      const line = buffer.slice(0, end).trim();
      buffer = buffer.slice(end + 1);
      if (line) yield JSON.parse(line) as AskEvent;
      end = buffer.indexOf('\n');
    }
    if (done) break;
  }
  if (buffer.trim()) yield JSON.parse(buffer) as AskEvent;
}

interface AskProps<Thing extends Found> {
  source: AskSearch<Thing>;
  /** The keys the box understands, the same as the search in words. */
  grammar: Grammar;
  /** The box text, stored by the panel so a switch of mode keeps its filters. */
  question: string;
  onQuestion: (question: string) => void;
  /** A key the panel handles first, saying whether it did. */
  onKey: (event: React.KeyboardEvent<HTMLInputElement>) => boolean;
  /** The suggestions and filter controls, drawn under the box. */
  below: ReactNode;
  onClose: () => void;
  /** The panel's own switch and close, drawn beside the box. */
  aside: ReactNode;
}

export const Ask = forwardRef(function Ask<Thing extends Found>(
  { source, grammar, question, onQuestion, onKey, below, onClose, aside }: AskProps<Thing>,
  ref: React.ForwardedRef<HTMLInputElement>,
) {
  const [running, setRunning] = useState(false);
  const [by, setBy] = useState<{ provider: string; model?: string | null } | null>(null);
  const providerName = useProviderName(by?.provider);
  const modelName = useModelName();
  const [steps, setSteps] = useState<string[]>([]);
  const [found, setFound] = useState<Thing[]>([]);
  const [failed, setFailed] = useState<string | null>(null);
  const [finished, setFinished] = useState(false);
  const [active, setActive] = useState(0);
  const run = useRef<AbortController | null>(null);
  const lastAsked = useRef('');

  useEffect(() => () => run.current?.abort(), []);

  const { filters, words } = split(question, grammar);

  const ask = async () => {
    const asked = words.trim();
    if (!asked) return;
    run.current?.abort();
    const mine = new AbortController();
    run.current = mine;
    lastAsked.current = question.trim();
    setRunning(true);
    setBy(null);
    setSteps([]);
    setFound([]);
    setFailed(null);
    setFinished(false);
    setActive(0);
    try {
      const answer = await api.request(source.url, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ...source.body?.(filters), question: asked, filters }),
        signal: mine.signal,
        deadlineMs: DEADLINE_MS,
      });
      if (!answer.ok || !answer.body) throw new Error(refusal(await answer.text()) || `the app responded ${answer.status}`);
      for await (const event of events(answer.body)) {
        if (event.type === 'started') setBy(event);
        else if (event.type === 'step') setSteps((had) => [...had, event.text]);
        else if (event.type === 'found') setFound((had) => [...had, event.item as Thing]);
        else if (event.type === 'failed') setFailed(event.error);
        else if (event.type === 'done') setFinished(true);
      }
    } catch (e) {
      if (!mine.signal.aborted) setFailed(e instanceof Error ? e.message : String(e));
    } finally {
      if (run.current === mine) {
        run.current = null;
        setRunning(false);
      }
    }
  };

  const stop = () => {
    run.current?.abort();
    run.current = null;
    setRunning(false);
    setSteps((had) => [...had, 'Stopped']);
  };

  const rows = found.map((thing) => ({ thing, place: source.row(thing) }));

  const open = (index: number) => {
    const row = rows[index];
    if (!row) return;
    onClose();
    row.place.open();
  };

  const keyed = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (onKey(event)) return;
    if (event.key === 'ArrowDown' && rows.length) {
      event.preventDefault();
      setActive((i) => Math.min(rows.length - 1, i + 1));
    } else if (event.key === 'ArrowUp' && rows.length) {
      event.preventDefault();
      setActive((i) => Math.max(0, i - 1));
    } else if (event.key === 'Enter') {
      event.preventDefault();
      // The same question again opens what it found; a new one is asked.
      if (rows[active] && question.trim() === lastAsked.current) open(active);
      else if (!running) void ask();
    }
  };

  return (
    <>
      <div className="border-b border-border/60 p-3">
        <div className="flex flex-wrap items-center gap-2">
          {/* eslint-disable-next-line jsx-a11y/no-autofocus */}
          <QueryBox
            ref={ref}
            autoFocus
            icon={<Sparkles aria-hidden="true" />}
            data-testid="ai-search-input"
            value={question}
            onChange={(e) => onQuestion(e.target.value)}
            onKeyDown={keyed}
            placeholder={source.placeholder}
            aria-label={source.label}
            spellCheck={false}
          />
          {running ? (
            <Button size="xs" variant="outline" data-testid="ai-search-stop" className="shrink-0" onClick={stop}>
              <Square className="h-3.5 w-3.5" aria-hidden="true" />
              Stop
            </Button>
          ) : (
            <Button
              size="xs"
              variant="outline"
              data-testid="ai-search-ask"
              className="shrink-0"
              aria-label="Ask"
              title="Ask (Enter)"
              disabled={!words.trim()}
              onClick={() => void ask()}
            >
              <CornerDownLeft className="h-3.5 w-3.5" aria-hidden="true" />
            </Button>
          )}
          {aside}
        </div>
        {below}
        {(running || by) && (
          <div data-testid="ai-search-by" className="mt-2 flex items-center gap-1.5 text-[11px] text-muted-foreground">
            {running && <Spinner size="2xs" />}
            <span>{by ? [providerName, modelName(by.model)].filter(Boolean).join(' · ') : 'Starting'}</span>
          </div>
        )}
      </div>

      <div data-testid="ai-search-results" className="min-h-0 flex-1 overflow-y-auto sm:max-h-[60vh] sm:flex-none">
        {rows.map(({ thing, place }, i) => (
          <Row
            key={place.key}
            inset="lg"
            selected={active === i}
            data-testid={place.testId}
            {...place.attrs}
            onMouseMove={() => setActive(i)}
            onClick={() => open(i)}
            className="py-1.5"
          >
            <div className="min-w-0 flex-1">
              {place.body}
              <p data-testid="ai-search-reason" className="mt-0.5 text-sm text-foreground/80">
                {thing.reason}
              </p>
            </div>
          </Row>
        ))}
        {steps.length > 0 && (
          <ol data-testid="ai-search-steps" className="space-y-0.5 px-4 py-2 font-mono text-xs text-muted-foreground">
            {steps.slice(-STEPS_SHOWN).map((step, i) => (
              <li key={`${steps.length}-${i}`} data-testid="ai-search-step" className="truncate">
                {step}
              </li>
            ))}
          </ol>
        )}
        {failed && (
          <p data-testid="ai-search-failed" className="px-4 py-3 text-sm text-red-500">
            {failed}
          </p>
        )}
        {finished && !found.length && !failed && (
          <p data-testid="ai-search-nothing" className="px-4 py-6 text-sm text-muted-foreground">
            {source.nothing}
          </p>
        )}
      </div>
    </>
  );
}) as <Thing extends Found>(props: AskProps<Thing> & { ref?: React.Ref<HTMLInputElement> }) => React.ReactElement;
