/**
 * One row of a conversation, and everything a row is made of.
 *
 * Every row is memoized. A conversation of two hundred messages re-rendered all
 * two hundred whenever one token arrived (each one's markdown parsed again, each
 * one's code highlighted again, each diff recomputed) because the rows were
 * built inline in the chat and re-rendered with it. As separate components
 * memoized on their own item, only the row that changed re-renders; the fold in
 * use-session.ts keeps every untouched item's identity, which is what makes that
 * true (bw-uiyz.5).
 *
 * Design: docs/agent-workbench.md §8.2.
 */
'use client';

import { createContext, memo, useContext, useEffect, useMemo, useReducer, useRef, useState, type ReactNode } from 'react';


import { Ban, Bot, Brain, Check, ChevronDown, ChevronRight, CircleCheckBig, Clock, Eye, Grid3x3, Hand, MessageSquare, MessagesSquare, RotateCcw, Users, Workflow } from 'lucide-react';

import { FILE_BADGE_CLASS, FILE_KINDS, fileKind } from '@/components/file-kinds';
import { MarkdownBody, type Mentions } from '@/components/markdown-body';
import { Badge, BadgeDot } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { Progress } from '@/components/ui/progress';
import { RadioGroup, RadioGroupItem, RadioGroupOption } from '@/components/ui/radio-group';
import { Row } from '@/components/ui/row';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';
import { AttachmentGrid, shownFrom } from '@/workbench/attachment-grid';
import { automatedBody } from '@/workbench/automated-body';
import { comparisonSpecs } from '@/workbench/chat-media';
import type { Doing } from '@/workbench/chat-state';
import { ChatWidgetView } from '@/workbench/chat-widget-view';
import { widgetSpecs } from '@/workbench/chat-widgets';
import { languageOf, languagesOf, paint, paintLines } from '@/workbench/colouring';
import { SUMMARY_FILL_CAP, summaryFill } from '@/workbench/compaction-progress';
import { DiffTable } from '@/workbench/diff-table';
import { forHowLong } from '@/workbench/elapsed';
import type { TranscriptTool } from '@/workbench/fold';
import { ImageComparisonView } from '@/workbench/image-comparison';
import { diffLines, hunksToRows } from '@/workbench/line-diff';
import { attachmentMarker, attachmentsIn } from '@/workbench/mentions';
import { useMessageActions } from '@/workbench/message-menu';
import { ownerAnswers } from '@/workbench/owner-answer';
import { ChipsInAControl, PathChip } from '@/workbench/path-chip';
import { withoutProposedPlans } from '@/workbench/proposed-plan';
import type { AskOption, ImagePayload, OnLook } from '@/workbench/protocol';
import { ANSWERED_BY_APP, NOBODY_ANSWERED, refuses } from '@/workbench/protocol';
import { colourOfBand, lookOfRan, markOfRan } from '@/workbench/ran-look';
import { ChatSignIn } from '@/workbench/sign-in-dialog';
import { Chipped, Line, SplitPaths, withChips } from '@/workbench/split-paths';
import { lookOf, markOf } from '@/workbench/system-message-style';
import { NEEDS_SIGNING_IN, opensOn, saidBy, type MachineRow } from '@/workbench/system-messages';
import { ranOfAcp, whatItRan, whileItRuns } from '@/workbench/tool-call-summary';
import { sendCommand, useLatestItem, type TranscriptItem } from '@/workbench/use-session';

/**
 * One permission card. Collapses to its answer once the human has clicked.
 *
 * `sentBy` and `askedBy` are set when a SUBAGENT raised the question. The
 * card then says whose question it is, because a card that reads as the chat's
 * own when a subagent raised it is asking the user to allow something nobody in
 * front of them chose to do (docs/agent-workbench.md §8.2.7).
 */
export const PermissionCard = memo(function PermissionCard({
  sessionId,
  askId,
  title,
  toolName,
  options,
  question,
  allowText,
  secret,
  href,
  chosen,
  chosenBy,
  sentBy,
  askedBy,
}: {
  sessionId: string;
  askId: string;
  title: string;
  toolName: string;
  options: AskOption[];
  question?: boolean;
  allowText?: boolean;
  secret?: boolean;
  href?: string;
  chosen: string | null;
  chosenBy?: typeof ANSWERED_BY_APP;
  sentBy?: string | null;
  askedBy?: string | null;
}) {
  const [pending, setPending] = useState<string | null>(null);
  const [answer, setAnswer] = useState('');
  // What it says about who is asking. A brief where the row had one, and the
  // plain fact where it did not: either way the user is told this is not the
  // agent they are talking to.
  const raisedBy = sentBy ? askedBy || 'a subagent of this chat' : null;

  if (chosen) {
    // What was chosen is an option id in the agent's own vocabulary — Claude
    // refuses with "reject", another agent with something else — so the id is
    // no use for telling a refusal from a permission. Its kind is the
    // protocol's word and is the same everywhere, and the option it belongs to
    // is right here. Comparing the id against "deny" instead meant that
    // pressing No on a real ACP card left the card reading "Denied · Edit
    // notes.txt" only in a test: live, it said "Allowed" for a tool the user
    // had just refused (bw-t26l.20).
    // A card can also be settled by nobody. Stopping a turn, or losing the
    // provider under it, closes every card still open and marks it with
    // NOBODY_ANSWERED — a word no agent offers as an option, so it matched
    // nothing here and fell through the `?? 'allow_once'` below to be drawn as
    // ALLOWED. A card saying the user allowed a tool they never answered is the
    // one thing a permission card exists to prevent (bw-t26l.20).
    // A card the app responded to says so. "Allowed" is a sentence about the
    // owner — it is what every other resolved card on this screen means — and
    // in the app's own permission mode they were never asked. A record of
    // approvals they cannot tell apart from their own is the thing that would make
    // the mode untrustworthy (bw-0z25.1).
    const answered =
      chosen === NOBODY_ANSWERED
        ? 'Stopped'
        : question
          ? 'Answered'
          : refuses(options.find((o) => o.id === chosen)?.kind ?? 'allow_once')
            ? 'Denied'
            : chosenBy === ANSWERED_BY_APP
              ? 'Approved automatically'
              : 'Allowed';
    return (
      <Panel
        data-testid="permission-card"
        data-ask-state="resolved"
        data-ask-id={askId}
        data-answered-by={chosenBy ?? undefined}
        data-tool-name={toolName}
        data-sent-by={sentBy ?? undefined}
        className="text-sm text-muted-foreground"
      >
        <span data-testid="permission-resolved" className="font-medium text-foreground">
          {answered}
        </span>
        {' · '}
        {title}
      </Panel>
    );
  }

  return (
    <Panel
      tone="attention"
      inset="md"
      data-testid="permission-card"
      data-ask-state="open"
      data-ask-id={askId}
      data-tool-name={toolName}
      data-sent-by={sentBy ?? undefined}
    >
      {raisedBy && (
        <Tooltip label={raisedBy}>
          <div data-testid="permission-asked-by" className="mb-1 truncate text-xs text-muted-foreground">
            Asked by {raisedBy}
          </div>
        </Tooltip>
      )}
      <div className="text-sm font-medium text-foreground">{question ? toolName : `Allow ${toolName}?`}</div>
      {/* Only when it says something the line above did not. An ACP permission
          request carries one human sentence for the call — "Edit notes.txt" —
          and it arrives as both the name and the detail, so the card asked
          "Allow Edit notes.txt?" and then repeated "Edit notes.txt" underneath
          it in mono, as though the second line were the file it was about
          (bw-t26l.20). Agents that do send a bare tool name still get both. */}
      {title !== toolName && (
        <div className="mt-0.5 break-all font-mono text-xs text-muted-foreground">{title}</div>
      )}
      {href && (
        <p className="mt-2 break-all text-xs">
          <Button mode="link" underlined="solid" size="inherit" asChild>
            <a href={href} target="_blank" rel="noreferrer">Open {href}</a>
          </Button>
        </p>
      )}
      <div className="mt-3 flex flex-wrap gap-2">
        {options.map((o) => (
          <Button
            key={o.id}
            size="sm"
            // The refusal is drawn as the quiet one. Asking whether the kind
            // was "deny" was asking about a word ACP does not use, so on every
            // real card the No button came out styled exactly like the Yes
            // beside it — the two answers to the question offered with equal
            // weight (bw-t26l.20).
            variant={refuses(o.kind) ? 'outline' : o.kind === 'allow_always' ? 'secondary' : 'primary'}
            disabled={pending !== null}
            data-testid={`permission-${o.id}`}
            // The option's id is the agent's own word — Claude says
            // "allow-once", another agent says something else — while its ACP
            // kind is the protocol's, and the same for every agent. Both are on
            // the button so anything looking for "the one that allows" can ask
            // for the kind rather than guess at a vocabulary (bw-t26l.20).
            data-ask-kind={o.kind}
            onClick={() => {
              setPending(o.id);
              void sendCommand({ type: 'ask.answer', sessionId, askId, optionId: o.id }).catch(() =>
                setPending(null),
              );
            }}
          >
            {o.label}
          </Button>
        ))}
        {allowText && (
          <form
            className="flex min-w-64 flex-1 gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              if (!answer.trim() || pending !== null) return;
              setPending('text');
              void sendCommand({ type: 'ask.answer', sessionId, askId, optionId: 'text', value: answer }).catch(() =>
                setPending(null),
              );
            }}
          >
            <Input
              type={secret ? 'password' : 'text'}
              value={answer}
              onChange={(event) => setAnswer(event.target.value)}
              disabled={pending !== null}
              aria-label="Answer"
              className="min-w-0 flex-1"
            />
            <Button type="submit" size="sm" disabled={!answer.trim() || pending !== null}>Answer</Button>
          </form>
        )}
      </div>
    </Panel>
  );
});

/**
 * Before and after in two columns, with only the lines that differ marked, and
 * the language of the file itself coloured through both of them (bw-4wcd.1).
 */
function EditPath({ path, raw = path, line }: { path: string; raw?: string; line?: number }) {
  const absolute = path.startsWith('/') || /^[A-Za-z]:[\\/]/.test(path);
  return absolute ? (
    <PathChip absolute={path} raw={raw} line={line ?? null} />
  ) : (
    <Chipped text={raw} line={line} />
  );
}

const CUT_END = /\n… and (\d+) more characters$/;

/** The full size of a body whose stored value says it was cut. */
function cutSize(text: string): number | null {
  const ending = text.match(CUT_END);
  return ending ? text.length - ending[0].length + Number(ending[1]) : null;
}

/** How many lines of a diff are drawn before the user asks for the rest. */
const COLLAPSED = 12;

/** How much of one line is drawn. */
const LINE_CHARS = 500;

/**
 * A line cut to what a card can hold, saying how much it left out.
 *
 * The wire caps an edit at four hundred lines, but a line has no cap of its
 * own: a base64 image written in one line crossed as one line of hundreds of
 * thousands of characters, wrapped into thousands of rows, and the user
 * scrolled for miles to get past one card (bw-p7xm).
 */
function clipLine(text: string | null): string | null {
  if (text === null || text.length <= LINE_CHARS) return text;
  return `${text.slice(0, LINE_CHARS)} … ${(text.length - LINE_CHARS).toLocaleString('en-US')} more characters`;
}

/**
 * How much changed, as the header says it.
 *
 * A count is the unit the user thinks in, and unlike a character count it
 * survives the wire: the server works it out before it cuts the text, so it is
 * exact even for an edit whose lines could not all be carried (bw-vl3q.3).
 */
function Counts({ added, removed }: { added: number; removed: number }) {
  return (
    <span className="shrink-0 tabular-nums" data-testid="diff-counts">
      <span className="text-emerald-500">+{added.toLocaleString('en-US')}</span>{' '}
      <span className="text-red-500">−{removed.toLocaleString('en-US')}</span>
    </span>
  );
}

/**
 * What an edit changed.
 *
 * The lines come from the hunks the wire worked out on the full text, so a
 * change near the bottom of a large file is drawn where it is rather than lost
 * behind a count of the characters the card was not sent. An edit small enough
 * to have crossed whole is still compared here, and a row stored before any of
 * this falls back to the measurement that was all it ever carried (bw-vl3q.3).
 */
function DiffView({ diff }: { diff: NonNullable<TranscriptTool['diff']> }) {
  const [open, setOpen] = useState(false);
  const { path, before, after, line, hunks, added, removed, omittedHunks, omittedLines } = diff;
  const beforeSize = cutSize(before);
  const afterSize = cutSize(after);
  // Once either side has been cut, the code left in it is arbitrary context:
  // it is not the whole change and it is not necessarily the changed part.
  // Drawing that partial text as a diff made large edits look precise while
  // saying almost nothing useful (bw-2xjd.1). Hunks are the answer to that —
  // they were taken before the cut — so they are preferred wherever they are.
  const cut = beforeSize !== null || afterSize !== null;
  const rows = (hunks ? hunksToRows(hunks) : cut ? [] : diffLines(before, after, line ?? 1)).map((r) =>
    r.kind === 'gap' ? r : { ...r, left: clipLine(r.left), right: clipLine(r.right) },
  );
  const counted = added !== undefined && removed !== undefined;
  // A diff longer than this opens on its first lines and is asked for in full,
  // the way a long diff reads anywhere else. Short of it there is nothing to
  // ask for, so no control is drawn at all (bw-vl3q.4).
  const long = rows.length > COLLAPSED;
  const shown = !long || open ? rows : rows.slice(0, COLLAPSED);
  const language = languageOf(path);
  // What the hunks could not carry, said rather than implied. A change left out
  // whole is the loss worth naming when there is one; lines are named only when
  // clipping one long run is the whole of what happened, which is the shape a
  // new file takes. Saying both at once read as arithmetic and not as a count.
  const left = omittedHunks
    ? `${omittedHunks.toLocaleString('en-US')} more ${omittedHunks === 1 ? 'change' : 'changes'}`
    : omittedLines
      ? `${omittedLines.toLocaleString('en-US')} more lines`
      : null;
  return (
    <Panel
      tone="frame"
      inset="none"
      data-testid="diff-view"
      data-diff-path={path}
      data-diff-language={language ?? ''}
      className="mt-1.5 overflow-hidden"
    >
      <div className="flex items-center justify-between gap-2 bg-muted/40 px-2 py-1 font-mono text-[11px] text-muted-foreground">
        <span className="truncate">
          <EditPath path={path} line={line} />
        </span>
        {counted ? <Counts added={added} removed={removed} /> : <span className="shrink-0">before → after</span>}
      </div>
      {rows.length > 0 ? (
        <>
          {/* Open or closed, the diff scrolls inside itself rather than
              pushing the conversation off the screen — a change of four
              hundred lines, or a dozen long ones, is a change the user
              should be able to skim past. */}
          <div className="max-h-[36rem] overflow-auto">
            <DiffTable rows={shown} language={language} />
          </div>
          {long && (
            <Row
              inset="xs"
              data-testid="diff-expand"
              aria-expanded={open}
              onClick={() => setOpen(!open)}
              className="border-t border-border/40 bg-muted/30 font-mono text-[11px] text-muted-foreground"
            >
              {open ? 'Show fewer lines' : `Show all ${rows.length.toLocaleString('en-US')} lines`}
            </Row>
          )}
          {left && (
            <div data-testid="diff-omitted" className="border-t border-border/40 bg-muted/20 px-2 py-1 font-mono text-[11px] text-muted-foreground">
              … and {left} not shown
            </div>
          )}
        </>
      ) : counted ? (
        // Counted, and nothing to draw: the two sides are the same.
        <div data-testid="diff-summary" className="px-2 py-1.5 font-mono text-[11px] text-muted-foreground">
          No lines changed
        </div>
      ) : (
        <div data-testid="diff-summary" className="grid grid-cols-2 font-mono text-[11px] leading-relaxed text-muted-foreground">
          <div className="bg-red-500/15 px-2 py-1.5">
            {before.length === 0 ? 'No previous content' : `${(beforeSize ?? before.length).toLocaleString('en-US')} characters hidden`}
          </div>
          <div className="border-l border-border/40 bg-emerald-500/15 px-2 py-1.5">
            {after.length === 0 ? 'No new content' : `${(afterSize ?? after.length).toLocaleString('en-US')} characters hidden`}
          </div>
        </div>
      )}
    </Panel>
  );
}

/**
 * What a command was asked to do, and what it printed.
 *
 * Cut to a height a reader can skim past, scrolling inside itself rather than
 * pushing the conversation off the screen.
 */
function Body({
  label,
  text,
  testId,
  language = null,
}: {
  label: string;
  text: string;
  testId: string;
  /** What to colour it as, when this body is code and we know which (§8.2.4). */
  language?: string | null;
}) {
  if (!text.trim()) return null;
  return (
    <div className="mt-1">
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground/70">{label}</div>
      {/* The frame is the Panel's; the text inside carries no edge of its own,
          and scrolls within it so a long output cannot push the conversation
          off the screen. */}
      <Panel inset="none" className="max-h-72 overflow-auto">
        <pre
          data-testid={testId}
          data-language={language ?? ''}
          className={cn(
            'whitespace-pre-wrap break-words px-2 py-1.5 font-mono text-xs leading-relaxed',
            language ? 'text-foreground/85' : 'text-muted-foreground',
          )}
        >
          <Numbered text={text} language={language} />
        </pre>
      </Panel>
    </div>
  );
}

/**
 * A body's text, coloured, keeping the line numbers a file read hands back.
 *
 * The SDK returns a file the way `cat -n` does — the number, a tab, the line —
 * and colouring that whole thing paints every line number as a number literal.
 * The numbers are lifted out, drawn grey, and only the code is painted
 * (bw-4wcd.2).
 */
function Numbered({ text, language }: { text: string; language: string | null }) {
  const split = useContext(SplitPaths);
  // Coloured once per text: a running call's row is drawn again on every
  // progress tick, and its output has not changed.
  const { lines, code, html, painted } = useMemo(() => {
    const lines = text.split('\n');
    if (!language) return { lines, code: lines, html: null, painted: null };
    const numbered = lines.filter((l) => /^\s*\d+\t/.test(l)).length;
    if (numbered < lines.length / 2) return { lines, code: null, html: withChips(paint(text, language), split), painted: null };
    // The numbers off, the file put back together, coloured as one thing and
    // then cut again — otherwise every line is read as if it were the first
    // (bw-4wcd.16).
    const code = lines.map((line) => (line.includes('\t') ? line.slice(line.indexOf('\t') + 1) : line));
    return { lines, code, html: null, painted: paintLines(code.join('\n'), language) };
  }, [text, language, split]);
  if (!language) return <Chipped text={text} />;
  if (code === null) {
    return html === null ? <Chipped text={text} /> : <span dangerouslySetInnerHTML={{ __html: html }} />;
  }
  return (
    <>
      {lines.map((line, i) => {
        const at = line.indexOf('\t');
        const gutter = at >= 0 ? line.slice(0, at) : '';
        return (
          <span key={i} data-testid="numbered-line">
            {at >= 0 && <span className="select-none text-muted-foreground/50">{gutter}{'\t'}</span>}
            <Line text={code[i]!} language={language} html={painted === null ? null : (painted[i] ?? null)} />
            {i < lines.length - 1 ? '\n' : ''}
          </span>
        );
      })}
    </>
  );
}

/**
 * What a command was asked to do, written out to be read.
 *
 * As JSON it was one escaped line — every newline in a file the agent wrote
 * came back as a literal backslash-n, so the one row a reader most wants to
 * read was the one they could not (bw-1u1.33). Each argument gets its own
 * heading and its value beneath it, whole lines intact.
 */
export function whatItWasAsked(input: Record<string, unknown>): string {
  const entries = Object.entries(input ?? {});
  if (entries.length === 0) return '';
  return entries
    .map(([key, value]) => {
      const written = typeof value === 'string' ? value : JSON.stringify(value, null, 2);
      // On one line when it fits there, which is most of them: a path, a flag,
      // a short command.
      return written.includes('\n') ? `${key}:\n${written}` : `${key}: ${written}`;
    })
    .join('\n');
}

/**
 * Whether one row is open. Closed until the user opens it, and their click is
 * the only thing that decides — there is no longer a control that opens every
 * row at once, and what they do not want to read they switch off by name
 * (bw-jkh2.13).
 *
 * A row that carries a diff is the exception, and opens itself: the diff IS
 * that row's answer, it used to be drawn under the card where no click could
 * put it away, and a change nobody can see without knowing to open the row is
 * the failure this replaced (bw-cso1.1).
 */
export function useOpen(start = false): [boolean, (open: boolean) => void] {
  return useState(start);
}

/**
 * One command, and everything it did behind a click.
 *
 * The output has always crossed the wire and was thrown away in the browser, so
 * a command could be seen running and never read — the manager's "i don't get
 * output in chat for that" (bw-1u1, docs/agent-workbench.md §8.2.4).
 */
/**
 * The mark every row a SUBAGENT produced carries: stepped in, with a line
 * down its left. One constant for the three kinds of row it can be — a command,
 * a sentence, a thought — because a subagent's work reading as one block is the
 * whole point, and three hand-written indents drift (bw-7ks.22.2).
 */
export const SUBAGENT_RAIL = 'ml-6 border-l-2 border-violet-500/50 pl-3';

/**
 * Whether a subagent produced this row, from the call it says it came from.
 *
 * Asked loosely on purpose. A row folded from a chat's own record — and a row
 * that reached the browser in a frame an older sidecar wrote — carries no such
 * field at all rather than an empty one, and a strict `!== null` reads that
 * absence as a subagent. Every message in the chat then wore the rail, and the
 * indent it adds beats the margin that holds the user's own messages to the
 * right, so the user's messages moved to the wrong end of the page (bw-jkh2.15).
 */
export const fromSubagentCall = (parentId: string | null | undefined): boolean => parentId != null;

/**
 * Whether these rows are drawn inside the subagent's own pane (agent-view.tsx).
 *
 * There every row is the subagent's, so the rail that tells its rows apart from
 * the chat's says nothing, and a stripe and an indent on every row of the pane
 * is all it adds.
 */
export const InSubagentPane = createContext(false);

/**
 * A call that addresses a subagent by id (`SendMessage`, `send_message`,
 * `close_agent` …) says which subagent it was instead: the server stamps its
 * name on the call as `addressee`. A call without one keeps the id.
 */
function namedAddressee(said: string, input: Record<string, unknown>, name: string | undefined): string {
  if (!name) return said;
  const id = [input.to, input.target].find((value): value is string => typeof value === 'string' && value.trim() !== '');
  return id ? said.split(id.trim()).join(name) : said;
}

/** The rail's classes where it means something, and nothing in the subagent's own pane. */
function useRail(): string {
  return useContext(InSubagentPane) ? '' : SUBAGENT_RAIL;
}

/**
 * Whether a row's own title already names this file.
 *
 * Loosely, on the last two segments, because a title is written for a reader
 * and cut to fit: `Read work/wheels.md` names `/home/x/proj/work/wheels.md`
 * even though it does not contain it.
 */
function namesPlace(title: string, path: string): boolean {
  const parts = path.split('/').filter(Boolean);
  const tail = parts.slice(-2).join('/');
  return title.includes(tail) || (parts.length > 0 && title.includes(parts[parts.length - 1]!));
}

export const ToolRow = memo(function ToolRow({
  item,
  nested,
  sessionId = '',
  onLook = () => {},
}: {
  item: Extract<TranscriptItem, { kind: 'tool' }>;
  nested: boolean;
  sessionId?: string;
  onLook?: OnLook;
}) {
  const rail = useRail();
  // What the row IS, asked of the row itself rather than of what a click has
  // fetched: a paged transcript keeps the kind and drops the diff, so this is
  // the only thing an edit row knows about itself before it is opened.
  const edit = Boolean(item.diff) || item.ranKind === 'edit';
  const [open, setOpen] = useOpen(edit);
  const [detail, setDetail] = useState<Pick<typeof item, 'input' | 'output' | 'diff'> | null>(null);
  const shown = detail ? { ...item, ...detail } : item;
  // A paged transcript leaves its bodies on the server. They are wanted the
  // moment the row is open — by the user's click, or, on an edit row, by the
  // row opening itself — so the fetch hangs off `open` and not off the click.
  useEffect(() => {
    if (!open || !item.detailsDeferred || detail || !sessionId) return;
    void request(
      `/api/workbench/tool?session=${encodeURIComponent(sessionId)}&tool=${encodeURIComponent(item.id)}`,
    ).then(async (res) => {
      if (res.ok) setDetail((await res.json()) as Pick<typeof item, 'input' | 'output' | 'diff'>);
    });
  }, [open, item.detailsDeferred, item.id, detail, sessionId]);
  const dot =
    item.status === 'running' ? 'text-amber-400 animate-pulse' : item.status === 'ok' ? 'text-emerald-500' : 'text-red-500';
  // A shell row's arguments ARE its command: written out as `key: value` it
  // read as a form rather than as the line that was run (bw-4wcd.2). Asked of
  // ACP as well as of the name, because "the shell tool is called Bash" is true
  // of one agent and the protocol says the same thing about all of them
  // (bw-t26l.20).
  const shell =
    (shown.name === 'Bash' || item.acpKind === 'execute') && typeof shown.input.command === 'string';
  const asked = shell ? String(shown.input.command) : whatItWasAsked(shown.input);
  const tongue = languagesOf(shown.name, shown.input);
  // A diff is a body: an edit row whose arguments the server dropped has
  // nothing else behind the click, and the toggle must still shut the diff.
  const hasBody = item.detailsDeferred || edit || asked !== '' || Boolean(shown.output?.trim());
  // Only the places the row does not already name. `Read wheels.md` with a chip
  // reading `work/wheels.md` under it says the same thing twice, and Read and
  // Edit are most of the rows in a chat -- the chips earn their line on a call
  // that touched several files, or one whose title names none of them.
  const places = (item.locations ?? []).filter(
    (place) => place.path !== shown.diff?.path && !namesPlace(item.title, place.path),
  );
  // What the call did, said in English behind a mark for the kind of thing it
  // was. A command no rule knows keeps the words it was typed in, and that is
  // the only shell text left on a closed row (bw-7ks.24).
  // Paged transcripts intentionally defer command bodies. The server already
  // classified the bounded input before removing it, so recomputing from `{}`
  // would degrade a precise persisted title (for example "Waited for child")
  // to a generic one ("Waited for a subagent") after reload.
  const ran = item.detailsDeferred && !detail && item.ranKind
    ? { said: item.title, kind: item.ranKind, grave: item.ranGrave ?? false }
    : whatItRan(shown.name, shown.input);
  // What ACP said it is, when no rule here recognises the name. A floor, not a
  // limit: a rule that knows the tool says what the call DID, and `execute`
  // says only that something ran (bw-t26l.20).
  const ranKind = ran?.kind ?? item.ranKind ?? ranOfAcp(item.acpKind) ?? undefined;
  const ranGrave = ran?.grave ?? item.ranGrave ?? false;
  const Mark = ranKind && markOfRan(ranKind);
  // A chain that deletes something is red whatever else it mostly did: the
  // sentence names the delete, and the mark must not say `test` in amber while
  // it does (bw-7ks.24.2).
  const mark = ranKind && (ranGrave ? colourOfBand('deleting') : lookOfRan(ranKind).mark);
  // The sentences are written for a finished row, so they are in the past. A
  // row with a spinner on it has not finished, and "Ran the tests" beside a
  // spinner says the opposite of the spinner (bw-7ks.24.6).
  const says = ran && (item.status === 'running'
    ? whileItRuns(ran.said)
    // Agent lifecycle/completion events carry the final actor-specific title.
    // Re-deriving it from the original prompt turns "reviewer finished" back
    // into "Started a subagent" after reload.
    : ranKind === 'agent' && item.title !== item.name ? item.title : ran.said);
  const shownSays = says && namedAddressee(says, shown.input, item.addressee);

  return (
    <div
      data-testid={nested ? 'subagent-tool-row' : 'tool-row'}
      // The call's own id, so a subagent's words can be shown to hang off THIS
      // row rather than merely to be indented near it (bw-7ks.22.2).
      data-tool-id={item.id}
      data-tool-status={item.status}
      data-tool-name={item.name}
      data-actor-id={item.execution?.actorId}
      data-actor-name={item.execution?.actorName ?? undefined}
      data-conversation-id={item.execution?.conversationId}
      data-parent-agent-id={item.execution?.parentActorId ?? undefined}
      data-ran-kind={ranKind}
      data-ran-band={ranKind ? lookOfRan(ranKind).band : undefined}
      data-grave={ranGrave ? 'yes' : undefined}
      data-open={open}
      className={cn(nested && rail)}
    >
      <Panel inset="none" className="px-2.5 py-1 font-mono text-xs text-muted-foreground md:py-1.5">
        <Row
          look="quiet"
          gap="md"
          inset="none"
          data-reach="row"
          data-testid="tool-toggle"
          disabled={!hasBody}
          onClick={() => setOpen(!open)}
        >
          <BadgeDot size="sm" solid className={dot} />
          {hasBody && (
            <ChevronRight className={cn('h-3 w-3 shrink-0 transition-transform', open && 'rotate-90')} />
          )}
          {Mark && <Mark data-testid="tool-mark" className={cn('h-3 w-3 shrink-0', mark)} />}
          {/* The row's own line is where the user sees an address most often
              — every command an agent runs opens with the folder it ran in — so
              the chips are here too, not only in the command behind the click.
              A span inside a button is fine; the conversation's own listener
              stops a chip's click reaching the toggle (bw-khe.13). */}
          <span className="relative top-px truncate">
            <ChipsInAControl.Provider value>
              {ranKind === 'edit' && shown.diff?.path.startsWith('/') ? (
                <>
                  Changed <EditPath path={shown.diff.path} raw={(says ?? item.title).replace(/^Changed\s+/, '')} line={shown.diff.line} />
                </>
              ) : (
                <Chipped text={shownSays ?? item.title} />
              )}
            </ChipsInAControl.Provider>
          </span>
          {/* How long it has been running, while it is running: a call that takes a
              minute must not look the same as one that took none. Once it is
              over, how long it took, off the times the record keeps, so the
              answer is still there after a reload (bw-iavgo.1). */}
          {item.status === 'running' ? (
            <RunningFor seconds={item.seconds} since={item.startedAt ?? 0} />
          ) : (
            tookMs(item) !== null && (
              <span data-testid="tool-took" className="shrink-0 tabular-nums">
                {tookFor(tookMs(item)!)}
              </span>
            )
          )}
          <span className="ml-auto shrink-0 uppercase tracking-wide">{item.status}</span>
        </Row>
        {/* What the subagent this call started is doing NOW, in its own words.
            Only while it is still going: once the call is over, what it did is
            in its answer and this line is a stale guess (bw-7ks.22.2). */}
        {item.summary && item.status === 'running' && (
          <p data-testid="tool-doing-now" className="truncate pl-4 pt-0.5 font-sans text-muted-foreground/80">
            {item.summary}
          </p>
        )}
        {open && (shown.diff ? (
          /* An edit's diff is the whole of what it did, and the arguments it
             was handed and the sentence it printed only say the same thing
             again in worse words. So the card holds the diff INSTEAD of them,
             and holds it behind its own click rather than under itself, where
             nothing could put a screen of changed lines away (bw-cso1.1). */
          <DiffView diff={shown.diff} />
        ) : (
          <>
            <Body label={shell ? 'ran' : 'asked'} text={asked} testId="tool-input" language={tongue.asked} />
            <Body label="printed" text={shown.output ?? ''} testId="tool-output" language={tongue.printed} />
          </>
        ))}
      </Panel>
      {/* Where the call touched, in the agent's own words rather than guessed
          out of its arguments. A search that looked in six files said nothing
          about any of them; the chips are clickable, the same as everywhere
          else an address appears (bw-t26l.20). */}
      {places.length > 0 && (
        <div data-testid="tool-locations" className="flex flex-wrap gap-1 pl-4 pt-0.5">
          {places.map((place) => (
            <EditPath
              key={`${place.path}:${place.line ?? ''}`}
              path={place.path}
              raw={place.path.split('/').slice(-2).join('/')}
              line={place.line ?? undefined}
            />
          ))}
        </div>
      )}
      {/* What the call answered with, when it answered with an image. Under
          the row rather than behind its click: a screenshot IS the answer, and
          an answer nobody can see without knowing to open the row is the
          failure this replaced (bw-t26l.20). */}
      {item.images && item.images.length > 0 && (
        <div className="pt-1">
          <AttachmentGrid files={shownFrom('assistant', item.images)} onLook={onLook} />
        </div>
      )}
    </div>
  );
});
/**
 * A line about the chat's own machinery: you stopped it, a busy service being
 * ridden out, the conversation being compacted, a rule of yours refusing the
 * turn, a subagent started, or a kind of message this app has no name for.
 *
 * It is a row of the same width and the same build as the commands around it,
 * in its family's colour (src/workbench/system-messages.ts) — which is what makes
 * an interrupt and a routine status ping tell themselves apart at a glance;
 * they used to be the same grey line (bw-jkh2, §8.2.4). It was tried as a small
 * chip centred on a hairline rule, which read as punctuation between the rows
 * rather than as one of them and lost the transcript its one column
 * (bw-jkh2.17).
 *
 * A run of one kind arrives folded, so the row carries how many times it
 * happened and opening it gives every one of them in order.
 *
 * A folded row is built fresh on every pass, so remembering it against its own
 * identity would remember nothing; it is remembered against what it says
 * instead, which is what keeps a word arriving in a message from redrawing
 * every row above it (bw-uiyz.5).
 */
export const SystemMessageLine = memo(
  function SystemMessageLine({ row }: { row: MachineRow }) {
    const [open, setOpen] = useOpen();
    const look = lookOf(row.family);
    const Mark = markOf(row.family);
    const opens = opensOn(row);
    return (
      <div
        data-testid="note-row"
        data-note-rank={row.rank}
        data-note-kind={row.kind}
        data-family={row.family}
        data-times={row.lines.length}
        data-open={open}
      >
        <Panel inset="none" className={cn('px-2.5 py-1 font-mono text-xs md:py-1.5', look.row)}>
          <Tooltip label={row.kind} wrapperClassName="w-full">
            <Row
              look="quiet"
              gap="md"
              inset="none"
              data-reach="row"
              data-testid="note-toggle"
              disabled={!opens}
              onClick={() => setOpen(!open)}
              // The line is painted in its family's colour, which lifting the
              // words to the ordinary text colour would wash out: it glows.
              className="hover:text-inherit hover:brightness-125"
            >
              <Mark className="h-3 w-3 shrink-0" />
              {opens && (
                <ChevronRight className={cn('h-3 w-3 shrink-0 transition-transform', open && 'rotate-90')} />
              )}
              <span className="truncate">{saidBy(row)}</span>
              {row.lines.length > 1 && (
                <Badge
                  size="xs"
                  shape="circle"
                  data-testid="note-times"
                  className={cn('shrink-0 tabular-nums', look.count)}
                >
                  {row.lines.length}
                </Badge>
              )}
              {/* Where a command says OK or FAILED, this says which of the six it
                  is — so the colour is never the only thing carrying it. */}
              <span className="ml-auto shrink-0 uppercase tracking-wide">{row.family}</span>
            </Row>
          </Tooltip>
          {/* Said plainly, with the way out beside it: the provider's own
              sentence names a token, and what it means is that this account
              has to be signed in again (bw-lep5.1). */}
          {NEEDS_SIGNING_IN.has(row.kind) && row.current && <ChatSignIn />}
          {open &&
            row.lines.map((line, i) => (
              <Body
                key={i}
                label={row.lines.length > 1 ? `${row.kind} · ${i + 1} of ${row.lines.length}` : row.kind}
                text={line.body ?? line.text}
                testId="note-body"
              />
            ))}
        </Panel>
      </div>
    );
  },
  (before, now) => sameRow(before.row, now.row),
);

/** Whether two folded rows would draw the same chip over the same words. */
function sameRow(a: MachineRow, b: MachineRow): boolean {
  return (
    a.id === b.id &&
    a.family === b.family &&
    a.kind === b.kind &&
    a.rank === b.rank &&
    a.current === b.current &&
    a.lines.length === b.lines.length &&
    a.lines.every((line, i) => line.text === b.lines[i]?.text && line.body === b.lines[i]?.body)
  );
}
/**
 * What the agent worked out on the way to its answer.
 *
 * Dim and out of the way, because it is not the answer; open while it is being
 * written, because that is the only thing on the screen during a long think, and
 * shut once the answer starts (docs/agent-workbench.md §8.2.2).
 */
export const ThinkingBlock = memo(function ThinkingBlock({ item }: { item: Extract<TranscriptItem, { kind: 'thinking' }> }) {
  const [openedByHand, setOpenedByHand] = useState<boolean | null>(null);
  const open = openedByHand ?? !item.done;
  const rail = useRail();
  // Provider chunks commonly put blank lines around a reasoning summary. They
  // are transport separators, not part of the thought: preserving them made
  // the body begin with a conspicuous empty column (bw-s9e4.1).
  const text = item.text.trim();
  const firstLine = text.split('\n')[0] ?? '';
  // Reasoning the provider withheld arrives as frames with no words: a heading with
  // nothing under it says less than nothing (bw-f1q.14).
  if (!text) return null;

  return (
    <div
      data-testid="thinking-block"
      data-done={item.done}
      data-sent-by={item.parentId ?? undefined}
      className={cn('text-sm', fromSubagentCall(item.parentId) && rail)}
    >
      <Row
        look="quiet"
        gap="md"
        inset="none"
        data-reach="row"
        data-testid="thinking-toggle"
        onClick={() => setOpenedByHand(!open)}
        className="text-xs uppercase tracking-wide text-muted-foreground"
      >
        <Brain className="h-3.5 w-3.5 shrink-0" />
        <span className="shrink-0">{item.done ? 'Thought' : 'Thinking'}</span>
        {!open && <span className="truncate font-normal normal-case opacity-70">{firstLine}</span>}
      </Row>
      {open && (
        <div className="mt-1 border-l-2 border-border/60 pl-3">
          <MarkdownBody className="text-sm italic leading-relaxed text-muted-foreground">
            {text}
          </MarkdownBody>
        </div>
      )}
    </div>
  );
});
/**
 * How long a finished call took, in ms, or null when the record cannot say.
 * A start and end in the same instant is a replay that dated everything by one
 * clock, not a call that took no time, so it says nothing either.
 */
function tookMs(item: TranscriptTool): number | null {
  const { startedAt = 0, endedAt = 0 } = item;
  return startedAt > 0 && endedAt > startedAt ? endedAt - startedAt : null;
}

/** A finished call's length; under a second is said as such, not as `0s`. */
function tookFor(ms: number): string {
  return ms < 1000 ? '<1s' : forHowLong(ms / 1000);
}

/**
 * A running call's count. Its own beat, so only this span redraws each second
 * and not the conversation around it (see WorkingLine). The provider's own count
 * wins when it gives one; otherwise it counts from when the call began.
 */
function RunningFor({ seconds, since }: { seconds: number; since: number }) {
  const [, beat] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    if (seconds > 0 || since <= 0) return;
    const timer = setInterval(beat, 1000);
    return () => clearInterval(timer);
  }, [seconds, since]);
  const shown = seconds > 0 ? seconds : since > 0 ? Math.floor((Date.now() - since) / 1000) : 0;
  if (shown <= 0) return null;
  return (
    <span data-testid="tool-elapsed" className="shrink-0 tabular-nums">
      {forHowLong(shown)}
    </span>
  );
}

/**
 * The line at the foot of the transcript, present exactly while the agent owes
 * an answer: a moving mark, what it is doing in its own words, and how long it
 * has been at it. Before this the screen could sit unchanged for ten seconds of
 * work and look identical to a finished one (bw-f1q.3).
 *
 * The beat that moves the count lives HERE, not in the chat around it: elapsed
 * time changes with no event to announce it, and a beat one level up redrew
 * every message in the conversation once a second for the whole of a long run
 * (bw-uiyz.5). Only this line is worth a second of anyone's attention.
 */
export function WorkingLine({
  label,
  detail,
  typicalMs,
  doing,
  since,
  turn,
  reported,
  waiting,
  thought,
}: {
  label: string;
  /**
   * What this particular one is, beside the label — the time a limit lifts, how
   * many subagents are running. Null when the state carries nothing beyond itself.
   */
  detail?: string | null;
  /**
   * What the bar fills against, in milliseconds. Null falls back to the median
   * measured across this whole machine (compaction-progress.ts).
   */
  typicalMs?: number | null;
  /**
   * Which of the things a chat does this is. Only compacting draws a bar —
   * see compaction-progress.ts for why it is the only state that can have one.
   */
  doing?: Doing;
  /** When the current step began, or null when nothing is owed. */
  since: number | null;
  /**
   * When the whole turn began, for the quieter number beside it, or null when
   * the step already says everything there is to say.
   */
  turn: number | null;
  /** The provider's own count for the call it is running, in seconds. */
  reported: number;
  waiting: boolean;
  /** Thinking the provider did but withheld, as its own estimate of the size. */
  thought: number;
}) {
  const [, beat] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    const timer = setInterval(beat, 1000);
    return () => clearInterval(timer);
  }, []);

  const counted = since ? Math.floor((Date.now() - since) / 1000) : 0;
  // The provider's own count for the call it names, and our own only when it has
  // not counted yet. Never the larger of the two: that is how one call's clock
  // ended up beside another call's name.
  const seconds = reported > 0 ? Math.round(reported) : counted;
  // The whole answer's length, which used to be the only number here. It says
  // how long this has been going on; it cannot say whether anything is stuck,
  // so it stands behind the step rather than in front of it (bw-jaoz.14.4).
  const turnSeconds = turn ? Math.floor((Date.now() - turn) / 1000) : 0;
  // The one state whose end can be predicted, and the one state that writes
  // nothing at all while it runs, so the clock is otherwise all a reader has.
  const filling = doing === 'compacting' && since ? summaryFill(Date.now() - since, typicalMs ?? undefined) : null;

  const line = (
    <div
      data-testid="working-line"
      data-seconds={seconds}
      data-turn-seconds={turnSeconds > 0 ? turnSeconds : undefined}
      data-waiting={waiting}
      className={cn('flex items-center gap-2 px-1 py-1 text-sm', waiting ? 'text-amber-400' : 'text-muted-foreground')}
    >
      {waiting ? (
        <Hand className="h-4 w-4 shrink-0 animate-pulse" aria-hidden="true" />
      ) : (
        <Spinner className="shrink-0 text-primary" />
      )}
      {/* Waiting on them is not the agent working, and the line must not pretend
          otherwise — it is the one state where the screen is asking, not telling. */}
      <span className="min-w-0 truncate font-mono text-xs">
        {waiting ? `Needs input · ${label}` : label}
        {/* The word says which of the things this is; this says which one of
            them. A chat that has stopped until a limit lifts is the case that
            makes it worth the room: "Retrying" on its own leaves the user
            with no idea whether to wait (bw-jaoz.14.8). Dropped when it only
            repeats the label, which a call in flight can make it do. */}
        {detail && detail !== label ? ` · ${detail}` : ''}
        {/* A think whose words are withheld still says how big it is getting —
            otherwise a two-minute think looks the same as a stuck one. */}
        {!waiting && thought > 0 ? ` · ~${Math.round(thought / 100) / 10}k thought` : ''}
      </span>
      <span data-testid="working-elapsed" className="shrink-0 font-mono text-xs tabular-nums opacity-70">
        {forHowLong(seconds)}
      </span>
      {/* Half the weight of the step beside it, because it answers the second
          question and not the one the spinner is watched for. */}
      {turnSeconds > 0 && (
        <Tooltip label="Turn duration">
          <span
            data-testid="working-turn"
            className="shrink-0 font-mono text-xs tabular-nums opacity-40"
          >
            {forHowLong(turnSeconds)} turn
          </span>
        </Tooltip>
      )}
    </div>
  );

  if (filling === null) return line;

  // Capped at the end and still running: the estimate was a median, so half of
  // all runs get here. The bar stops showing progress it cannot measure and
  // pulses to show that it is still running.
  const capped = filling >= SUMMARY_FILL_CAP;
  return (
    <div className="flex flex-col gap-1">
      {line}
      <Progress
        data-testid="compaction-progress-bar"
        data-fill={Math.round(filling * 100)}
        data-capped={capped}
        aria-label="Compaction progress"
        value={Math.round(filling * 100)}
        size="xs"
        // Fed a reading a second: it glides between them.
        pace="steady"
        // Compact, which is what the user asked for: a bar the width of the words
        // above it reads as a bar. Stretched across the whole transcript it
        // read as a hairline rule under the line, and a rule is not a
        // measurement of anything.
        className={cn('mx-1 w-40 max-w-full', capped && 'animate-pulse')}
      />
    </div>
  );
}


/**
 * What was said, by them or by the agent.
 *
 * The costly one: every message is markdown, parsed and coloured and searched
 * for the cards and reports it names. Remembered against its own item, so a word
 * arriving into the message being written does not parse the two hundred before
 * it again (bw-uiyz.5).
 */
const MessageRow = memo(function MessageRow({
  item,
  mentions,
  onLook,
}: {
  item: Extract<TranscriptItem, { kind: 'message' }>;
  mentions: Mentions;
  onLook: OnLook;
}) {
  const sentBy = item.parentId;
  const rail = useRail();
  // Right-click, or a long press on a phone, for what can be done with it
  // (bw-yszdw).
  const actions = useMessageActions(item);
  // A message box holds only words. Every widget (a task card, a chart, a
  // control, a root access grant) is a card of its own beside the words,
  // never a card inside the box, whether a command printed it or the agent
  // wrote it into a reply.
  const files = shownFrom(item.role === 'user' ? 'user' : 'assistant', item.images);
  const box = cn(
    'rounded-lg px-3 py-2 text-sm leading-relaxed text-foreground',
    item.role === 'user'
      ? 'border-l-2 border-primary/70 bg-primary/15'
      : 'border-r-2 border-muted-foreground/40 bg-muted/40',
  );
  return (
    <>
    <div
      {...actions.box}
      data-testid={item.role === 'assistant' ? 'assistant-message' : 'user-message'}
      // Which call this came from, when it came from a subagent rather than from
      // the agent you are talking to (bw-7ks.22.2).
      data-sent-by={sentBy ?? undefined}
      // The presenter call these widgets came from, when no reply carried
      // them (bw-yh4nu).
      data-presented-by={item.presentedBy}
      data-actor-id={item.execution?.actorId}
      data-actor-name={item.execution?.actorName ?? undefined}
      data-conversation-id={item.execution?.conversationId}
      data-parent-agent-id={item.execution?.parentActorId ?? undefined}
      // The answer takes the column; what they typed stays narrower and to
      // the right, which is what tells the two apart without a label.
      //
      // Each also wears an edge in its own colour, and the two sit on opposite
      // sides — theirs on the left, the agent's on the right. A conversation is
      // mostly commands, and a tint alone did not carry far enough down a page
      // of them to find a sentence by; the edge is what makes a message findable
      // at a scroll's speed (bw-jkh2.16, bw-jkh2.18). The violet rail is not
      // used here: it means a SUBAGENT wrote the row, and it wins over the
      // speaker's own edge when both are true.
      //
      // The agent's side takes the column by being left to fill it, never by
      // being told to be the whole of it: a width of 100% is measured from the
      // frame, not from where the message actually starts, so a subagent's
      // message — which is indented under the call that started it — reached past
      // the right edge by exactly that indent and gave the whole conversation a
      // sideways scrollbar (bw-n6yh.14).
      className={cn(
        'space-y-2 text-sm [&_[data-testid=chat-widget]]:my-0',
        item.role === 'user' && 'ml-auto max-w-[75ch]',
        fromSubagentCall(sentBy) && rail,
      )}
    >
      {/* Their own message shows every file it carries; the agent's shows
          only what there is something to look at (bw-oamr.9). */}
      <RichMessageContent
        item={item}
        mentions={mentions}
        onLook={onLook}
        box={box}
        head={files.length > 0 ? <AttachmentGrid key="files" files={files} onLook={onLook} /> : null}
      />
    </div>
    {/* Beside the box, not in it: the menu is portalled out of the page but
        not out of React, and a press on it would bubble into the message's
        own handlers and ask for the menu again. */}
    {actions.menu}
    </>
  );
});

/** The marks an automated message can wear, by name. */
const MARKS = {
  approved: CircleCheckBig,
  reopened: RotateCcw,
  declined: Ban,
  answered: Check,
  workflow: Workflow,
  grid: Grid3x3,
  worker: Bot,
  limit: Clock,
  chat: MessagesSquare,
  team: Users,
  watcher: Eye,
  message: MessageSquare,
} as const;
type MarkName = keyof typeof MARKS;

/** The mark a line wears: an answer by what was answered, anything else by who sent it. */
function markFor(kind: string, line: string): MarkName {
  if (/^(You|Workflow) (approved|created)/.test(line)) return 'approved';
  if (line.startsWith('You reopened')) return 'reopened';
  if (/^You (rejected|discarded|cancelled)/.test(line)) return 'declined';
  if (kind === 'task' || kind === 'proposal' || line.startsWith('You ')) return 'answered';
  if (kind === 'workflow' || kind === 'grid' || kind === 'worker' || kind === 'limit' || kind === 'chat' || kind === 'team' || kind === 'watcher') return kind;
  return 'message';
}

/** Who sent an answer recorded before messages said where they came from, read from its line. */
function kindOfAnswer(line: string): string {
  if (line.startsWith('Workflow ')) return 'workflow';
  if (/proposal|^You chose /.test(line)) return 'proposal';
  if (/grid|N\/A|template/.test(line)) return 'grid';
  return 'task';
}

/** What an automated message is drawn from: who sent it, and its lines. */
interface Automated {
  kind: string;
  lines: string[];
}

/**
 * Whether a message is one Atelier sent on its own, and how to draw it. A
 * message says so when it carries `from`; an answer recorded before that is
 * still told apart by the fixed words the server wrote it in (owner-answer.ts).
 */
function automatedOf(item: Extract<TranscriptItem, { kind: 'message' }>): Automated | null {
  if (item.role !== 'user' || item.images.length || fromSubagentCall(item.parentId)) return null;
  const answers = ownerAnswers(item.text);
  if (item.from) {
    const lines = answers && answers.length > 1 ? answers.map((a) => a.line) : [item.from.label];
    return { kind: item.from.kind, lines };
  }
  if (!answers) return null;
  return { kind: kindOfAnswer(answers[0].line), lines: answers.map((a) => a.line) };
}

/**
 * A message Atelier sent into the chat on its own (a workflow stage, the
 * owner's answer to a task, proposal or grid, a worker's report) as one muted
 * line with a mark for who sent it, not as a message they typed. What the agent
 * was told in full is on hover, and under the line when it is unfolded.
 */
const AutomatedMessageRow = memo(function AutomatedMessageRow({ id, automated, full, mentions }: { id: string; automated: Automated; full: string; mentions: Mentions }) {
  const [open, setOpen] = useState(false);
  const body = useMemo(() => automatedBody(full, automated.lines[0] ?? ''), [full, automated.lines]);
  const marks = automated.lines.map((line) => markFor(automated.kind, line));
  return (
    <div data-testid="automated-message" data-message-id={id} data-from={automated.kind} data-mark={marks[0]}
      className="ml-auto max-w-[75ch] text-xs text-muted-foreground">
      <div className="flex min-w-0 items-center justify-end gap-1.5">
        <div className="min-w-0 space-y-0.5">
          {automated.lines.map((line, index) => {
            const Mark = MARKS[marks[index]];
            return (
              <Tooltip key={index} label={body.text}>
                <div tabIndex={0} data-testid="automated-message-line" className="flex min-w-0 items-center justify-end gap-1.5 rounded-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
                  <Mark aria-hidden className="size-3.5 shrink-0" />
                  <span className={cn('min-w-0', open ? 'break-words' : 'truncate')}>{line}</span>
                </div>
              </Tooltip>
            );
          })}
        </div>
        <Button type="button" variant="ghost" size="none" data-testid="automated-message-toggle" aria-expanded={open}
          aria-label={open ? 'Hide full message' : 'Show full message'}
          className="size-4 shrink-0 text-muted-foreground" onClick={() => setOpen((o) => !o)}>
          <ChevronDown aria-hidden className={cn('size-3.5 transition-transform', open && 'rotate-180')} />
        </Button>
      </div>
      {open && (
        <Panel tone="frame" data-testid="automated-message-full"
          className="ml-auto mt-1.5 w-fit min-w-0 max-w-full text-left text-foreground break-words [overflow-wrap:anywhere]">
          {body.sender && (
            <div className="mb-1 flex items-center gap-1 text-muted-foreground">
              From {mentions.reference ? mentions.reference('chat', body.sender) : body.sender}
            </div>
          )}
          <MarkdownBody className="text-sm" mentions={mentions}>{body.text}</MarkdownBody>
          {body.messageId && (
            <div data-testid="automated-message-meta" className="mt-1.5 text-muted-foreground">
              {body.messageId}{body.replyTo && ` · reply to ${body.replyTo}`}
            </div>
          )}
        </Panel>
      )}
    </div>
  );
});

/**
 * Where each attachment's chip goes in the words of a message.
 *
 * The message input draws an attachment twice and on purpose: a thumbnail in the
 * tray above, and a chip inline at the point in the sentence where it was
 * attached. A sent message drew the thumbnail and not the chip — in its place
 * were the app's own `[Image: name]` words, which is what the user reported.
 * So the chip is drawn here too, from the offset the composer recorded
 * (bw-oamr.4). The images keep the grid above regardless; the chip is an
 * addition to the message, never a replacement for the image.
 *
 * The offsets only mean anything against the text they were taken from, and
 * the drawn text is not always it: `withoutProposedPlans` takes a plan out and
 * trims the ends, either of which moves everything after. Trimming is a fixed
 * shift and is worked around; a plan actually taken out is not, and those
 * attachments simply go without a chip. Nothing is lost either way, because the
 * image itself is in the grid above and never depended on this.
 */
function chipsInPlace(item: Extract<TranscriptItem, { kind: 'message' }>): { at: number; image: ImagePayload }[] {
  const drawn = withoutProposedPlans(item.text);
  const lead = item.text.length - item.text.replace(/^\s+/, '').length;
  if (drawn !== item.text.trim()) return [];
  return item.images
    .filter((image) => image.at !== undefined)
    .map((image) => ({ at: Math.max(0, Math.min(drawn.length, image.at! - lead)), image }))
    .sort((a, b) => a.at - b.at);
}

/**
 * The words with a marker written in wherever an attachment was dropped.
 *
 * Splicing the chip in as its own element meant splitting the prose into a
 * block either side of it, and two markdown blocks stack: the chip landed on a
 * line of its own instead of sitting in the sentence the way the message input
 * shows it. A marker goes through as text, so the words stay one block and the
 * same rewriting step that chips a card id mid-sentence chips this (bw-oamr.4).
 */
function withChipMarkers(text: string, chips: { at: number; image: ImagePayload }[]): string {
  let out = '';
  let cursor = 0;
  chips.forEach(({ at }, index) => {
    out += text.slice(cursor, at) + attachmentMarker(index);
    cursor = at;
  });
  return out + text.slice(cursor);
}

/**
 * One attachment, as the chip the message input gives it.
 *
 * The same recipe as a path a reader typed (`path-chip.tsx`) and as the
 * composer's own widget (`composer-editor.tsx`): the badge variants, the file
 * kind's colour, the file kind's icon. There is meant to be one chip in this
 * app and this is it — a second one built manually is exactly the drift
 * bw-e9p5.1 closed.
 */
function AttachmentChip({ image, onLook }: { image: ImagePayload; onLook: OnLook }) {
  const kind = fileKind(image.alt);
  const Icon = FILE_KINDS[kind].icon;
  return (
    <Tooltip label="Open full size">
      <Badge
        asChild
        variant="primary"
        appearance="outline"
        size="sm"
        shape="circle"
        wrap
        className={cn(FILE_BADGE_CLASS, 'cursor-zoom-in', FILE_KINDS[kind].color)}
      >
        {/* `size="none"`: the badge around it already sets the height, the
            side padding and the type. The button is here for what it does —
            the pointer, the focus ring — not for a box of its own.

            And nothing else. It wore a `font-inherit` copied from another chip,
            which is not a class this project builds — but tailwind-merge reads
            it as an answer to the font-family question and drops the chip's own
            `font-mono` on the way past, so the name was drawn in the page's
            face at the pill's eleven pixels while its descenders ran into the
            border. The manager photographed it: the letters sitting low in the
            badge, not like any other badge in the app (bw-oamr.6). */}
        <Button
          type="button"
          variant="foreground"
          size="none"
          data-testid="message-attachment-badge"
          data-file-kind={kind}
          onClick={() => onLook(image)}
        >
          <Icon className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
          <span>{image.alt}</span>
        </Button>
      </Badge>
    </Tooltip>
  );
}

const RICH_BLOCK = /```(atelier-widget|atelier-image-compare)\s*\n([\s\S]*?)\n```/g;

/** Keeps a rich block where it was written instead of hoisting every visual above the prose. */
function RichMessageContent({ item, mentions, onLook, box, head }: {
  item: Extract<TranscriptItem, { kind: 'message' }>;
  mentions: Mentions;
  onLook: OnLook;
  /** The message box the words are drawn in. */
  box: string;
  /** What heads the first box: the message's attachments, if any. */
  head: ReactNode;
}) {
  // Each part is words, drawn in a message box, or a widget, drawn on its own.
  const parts: Array<{ words: boolean; node: ReactNode }> = [];
  const comparisons = item.comparisons ?? [];
  const widgets = item.widgets ?? [];
  let comparisonIndex = 0;
  let widgetIndex = 0;
  let textAt = 0;
  let part = 0;
  const blocks = new RegExp(RICH_BLOCK.source, RICH_BLOCK.flags);
  let match: RegExpExecArray | null;

  const chips = chipsInPlace(item);
  // The markers ride inside the words, so every offset below — the fenced
  // blocks the regex finds, the slices handed to `words` — is measured against
  // the same string the markers are in.
  const visibleText = withChipMarkers(withoutProposedPlans(item.text), chips);
  // The same mentions from one frame to the next while the words stream in, so
  // the paragraphs already written are not parsed again (MarkdownBody). The
  // chips are read at the moment a marker is drawn; which images they are is
  // what the memo keys on.
  const chipsNow = useRef(chips);
  chipsNow.current = chips;
  const drawn = useMemo<Mentions>(() => ({
    ...mentions,
    split: (text) => attachmentsIn(text, mentions.split),
    attachment: (index) => {
      const chip = chipsNow.current[index];
      return chip ? <AttachmentChip image={chip.image} onLook={onLook} /> : null;
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the images are what the chips are
  }), [mentions, onLook, item.images]);
  const words = (text: string) => {
    if (text.trim()) parts.push({ words: true, node: <MarkdownBody key={`words-${part++}`} className="text-sm" mentions={drawn}>{text}</MarkdownBody> });
  };
  const span = (from: number, to: number) => words(visibleText.slice(from, to));

  while ((match = blocks.exec(visibleText)) !== null) {
    span(textAt, match.index);
    const source = match[0];
    if (match[1] === 'atelier-widget' && widgetSpecs(source).length > 0 && widgets[widgetIndex]) {
      parts.push({ words: false, node: <ChatWidgetView key={`widget-${part++}`} widget={widgets[widgetIndex++]!} /> });
    } else if (match[1] === 'atelier-image-compare' && comparisonSpecs(source).length > 0 && comparisons[comparisonIndex]) {
      parts.push({ words: false, node: <ImageComparisonView key={`comparison-${part++}`} comparison={comparisons[comparisonIndex++]!} onLook={onLook} /> });
    } else {
      words(source);
    }
    textAt = blocks.lastIndex;
  }
  span(textAt, visibleText.length);

  // Words that run together share one box; a widget ends it.
  const drawnParts: ReactNode[] = [];
  let run: ReactNode[] = head ? [head] : [];
  const close = () => {
    if (run.length) drawnParts.push(<div key={`box-${drawnParts.length}`} data-testid="message-box" className={box}>{run}</div>);
    run = [];
  };
  for (const { words: isWords, node } of parts) {
    if (isWords) {
      run.push(node);
    } else {
      close();
      drawnParts.push(node);
    }
  }
  close();
  return <>{drawnParts}</>;
}

export const PlanProposalCard = memo(function PlanProposalCard({
  item,
  sessionId,
}: {
  item: Extract<TranscriptItem, { kind: 'plan' }>;
  sessionId: string;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  const [feedback, setFeedback] = useState('');
  const [pending, setPending] = useState(false);
  const action = item.actions.find((candidate) => candidate.id === selected) ?? null;

  if (item.status === 'proposed' && item.actions.length === 0) {
    return (
      <Panel data-testid="plan-card" data-plan-state="published" className="space-y-3">
        <div className="text-sm font-medium text-foreground">Plan</div>
        <MarkdownBody className="text-sm">{item.markdown}</MarkdownBody>
      </Panel>
    );
  }

  if (item.status !== 'proposed') {
    const resolved = item.actions.find((candidate) => candidate.id === item.actionId);
    return (
      <Panel data-testid="plan-card" data-plan-state={item.status} className="space-y-3">
        <div className="flex items-center justify-between gap-3">
          <span className="text-sm font-medium text-foreground">Proposed plan</span>
          <Badge variant="secondary">{item.status === 'changes_requested' ? 'Changes requested' : item.status}</Badge>
        </div>
        <MarkdownBody className="text-sm">{item.markdown}</MarkdownBody>
        {/* The badge already says changes were asked for; the text is what is left to show. */}
        {item.feedback ? (
          <Panel tone="nested" inset="md" data-testid="plan-feedback" role="group" aria-label="Requested changes">
            <p className="whitespace-pre-wrap text-sm text-foreground">{item.feedback}</p>
          </Panel>
        ) : (
          <div className="text-xs text-muted-foreground">{resolved?.label ?? item.actionId}</div>
        )}
      </Panel>
    );
  }

  return (
    <Panel tone="attention" inset="md" data-testid="plan-card" data-plan-state="proposed">
      <div className="text-sm font-medium text-foreground">Proposed plan</div>
      <Panel tone="nested" inset="md" className="mt-3">
        <MarkdownBody className="text-sm">{item.markdown}</MarkdownBody>
      </Panel>
      <RadioGroup
        className="mt-3"
        aria-label="What to do with the plan"
        value={selected ?? ''}
        onValueChange={setSelected}
      >
        {item.actions.map((candidate) => (
          <RadioGroupOption key={candidate.id} value={candidate.id} means={candidate.description}>
            <span className="font-medium">{candidate.label}</span>
          </RadioGroupOption>
        ))}
      </RadioGroup>
      {action?.acceptsFeedback && (
        <Textarea
          className="mt-3 min-h-24"
          aria-label="Requested plan changes"
          placeholder="Describe what should change"
          value={feedback}
          onChange={(event) => setFeedback(event.target.value)}
        />
      )}
      <div className="mt-3 flex justify-end">
        <Button
          size="sm"
          disabled={!action || pending || (action.acceptsFeedback === true && !feedback.trim())}
          onClick={() => {
            if (!action) return;
            setPending(true);
            void sendCommand({
              type: 'plan.respond', sessionId, proposalId: item.id,
              response: { actionId: action.id, ...(feedback.trim() ? { feedback: feedback.trim() } : {}) },
            }).catch(() => setPending(false));
          }}
        >
          {pending ? 'Sending…' : 'Continue'}
        </Button>
      </div>
    </Panel>
  );
});

/** The custom answer's place in a single-answer question's radio group. */
const CUSTOM_ANSWER = '\u0000custom';

interface DraftQuestionAnswer {
  optionIds: string[];
  custom: boolean;
  customText: string;
  note: string;
  noteOpen: boolean;
}

export const QuestionCard = memo(function QuestionCard({
  item,
  sessionId,
}: {
  item: Extract<TranscriptItem, { kind: 'question' }>;
  sessionId: string;
}) {
  const [drafts, setDrafts] = useState<Record<string, DraftQuestionAnswer>>(() => Object.fromEntries(
    item.questions.map((question) => [question.id, {
      optionIds: [], custom: question.selection === 'text', customText: '', note: '', noteOpen: false,
    }]),
  ));
  const [pending, setPending] = useState(false);
  const change = (questionId: string, update: (draft: DraftQuestionAnswer) => DraftQuestionAnswer) => {
    setDrafts((current) => ({ ...current, [questionId]: update(current[questionId]!) }));
  };
  const complete = item.questions.every((question) => {
    const draft = drafts[question.id]!;
    if (question.selection === 'text') return Boolean(draft.customText.trim());
    if (draft.custom && !draft.customText.trim()) return false;
    return draft.optionIds.length > 0 || (draft.custom && Boolean(draft.customText.trim()));
  });

  if (item.unanswered && !item.answers) {
    return (
      <Panel data-testid="question-card" data-question-state="resolved" className="space-y-2">
        <div className="text-sm font-medium text-foreground">Not answered</div>
        {item.questions.map((question) => (
          <div key={question.id} className="text-sm font-medium text-muted-foreground">{question.header}</div>
        ))}
      </Panel>
    );
  }

  if (item.answers) {
    return (
      <Panel data-testid="question-card" data-question-state="resolved" className="space-y-2">
        <div className="text-sm font-medium text-foreground">Answered</div>
        {item.questions.map((question) => {
          const answer = item.answers!.find((candidate) => candidate.questionId === question.id);
          const labels = answer?.optionIds.map((id) => question.options.find((option) => option.id === id)?.label ?? id) ?? [];
          if (answer?.customText) labels.push(question.secret ? '••••••••' : answer.customText);
          return (
            <div key={question.id} className="text-sm">
              <span className="font-medium text-foreground">{question.header}</span>
              <span className="text-muted-foreground"> · {labels.join(', ')}</span>
              {answer?.note && (
                <p data-testid="question-note" className="mt-1 whitespace-pre-wrap text-muted-foreground">
                  Note: {answer.note}
                </p>
              )}
            </div>
          );
        })}
      </Panel>
    );
  }

  return (
    <Panel tone="attention" inset="md" data-testid="question-card" data-question-state="open">
      <div className="space-y-6">
        {item.questions.map((question) => {
          const draft = drafts[question.id]!;
          // One answer of several is a radio group, the custom answer one of
          // its choices; several answers are a row of checkboxes. The rows are
          // drawn the same either way: the whole of each is the target.
          const single = question.selection === 'single';
          const choose = (optionId: string) => change(question.id, (current) => {
            const selected = current.optionIds.includes(optionId);
            return { ...current, optionIds: selected ? current.optionIds.filter((id) => id !== optionId) : [...current.optionIds, optionId] };
          });
          const pickOne = (value: string) => change(question.id, (current) => (
            value === CUSTOM_ANSWER ? { ...current, custom: true, optionIds: [] } : { ...current, custom: false, optionIds: [value] }
          ));
          const options = question.options.map((option) => {
            const selected = draft.optionIds.includes(option.id);
            return (
              <Panel asChild key={option.id} tone={selected ? 'accent' : 'frame'} className={cn(
                'flex cursor-pointer items-start gap-3',
                !selected && 'hover:bg-muted/50',
              )}>
                <label>
                  {single ? (
                    <RadioGroupItem className="mt-0.5" value={option.id} aria-label={option.label} />
                  ) : (
                    <Checkbox
                      className="mt-0.5"
                      checked={selected}
                      onCheckedChange={() => choose(option.id)}
                      aria-label={option.label}
                    />
                  )}
                  <span className="min-w-0 flex-1">
                    <span className="block text-sm font-medium text-foreground">{option.label}</span>
                    {option.description && <span className="mt-0.5 block text-xs text-muted-foreground">{option.description}</span>}
                    {option.preview && (
                      // Opening the preview is not choosing the option.
                      <Collapsible className="mt-2 text-xs" onClick={(event) => event.stopPropagation()}>
                        <CollapsibleTriggerRow size="sm">Preview</CollapsibleTriggerRow>
                        <CollapsibleContent>
                          <MarkdownBody className="mt-2 text-xs">{option.preview}</MarkdownBody>
                        </CollapsibleContent>
                      </Collapsible>
                    )}
                  </span>
                </label>
              </Panel>
            );
          });
          const custom = (question.allowCustom || question.selection === 'text') && (
            <Panel tone={draft.custom ? 'accent' : 'default'} className={cn('flex items-start gap-3', !single && 'mt-2')}>
              {single ? (
                <RadioGroupItem className="mt-0.5" value={CUSTOM_ANSWER} aria-label="Custom answer" />
              ) : question.selection !== 'text' && (
                <Checkbox
                  className="mt-0.5"
                  checked={draft.custom}
                  aria-label="Custom answer"
                  onCheckedChange={(checked) => change(question.id, (current) => ({ ...current, custom: checked === true }))}
                />
              )}
              <Input
                type={question.secret ? 'password' : 'text'}
                aria-label={question.selection === 'text' ? 'Answer' : 'Custom answer text'}
                placeholder={question.selection === 'text' ? 'Type your answer' : 'Something else…'}
                value={draft.customText}
                onChange={(event) => change(question.id, (current) => ({
                  ...current, custom: true, customText: event.target.value,
                  ...(single ? { optionIds: [] } : {}),
                }))}
              />
            </Panel>
          );
          return (
            <fieldset key={question.id} className="min-w-0">
              <legend className="text-sm font-semibold text-foreground">{question.header}</legend>
              <div className="mt-1 text-sm text-muted-foreground">{question.prompt}</div>
              {single ? (
                <RadioGroup
                  className="mt-3"
                  aria-label={question.header}
                  value={draft.custom ? CUSTOM_ANSWER : draft.optionIds[0] ?? ''}
                  onValueChange={pickOne}
                >
                  {options}
                  {custom}
                </RadioGroup>
              ) : (
                <>
                  {question.selection !== 'text' && <div className="mt-3 grid gap-2">{options}</div>}
                  {custom}
                </>
              )}
              <Button
                type="button"
                variant="dim"
                size="xs"
                className="mt-1 px-1"
                onClick={() => change(question.id, (current) => ({ ...current, noteOpen: !current.noteOpen }))}
              >
                {draft.noteOpen ? 'Hide note' : 'Add note'}
              </Button>
              {draft.noteOpen && (
                <Textarea
                  className="mt-2 min-h-20"
                  aria-label={`Note for ${question.header}`}
                  placeholder="Optional context for this answer"
                  value={draft.note}
                  onChange={(event) => change(question.id, (current) => ({ ...current, note: event.target.value }))}
                />
              )}
            </fieldset>
          );
        })}
      </div>
      <div className="mt-5 flex justify-end">
        <Button
          size="sm"
          disabled={!complete || pending}
          onClick={() => {
            setPending(true);
            void sendCommand({
              type: 'question.answer', sessionId, requestId: item.id,
              response: { answers: item.questions.map((question) => {
                const draft = drafts[question.id]!;
                return {
                  questionId: question.id, optionIds: draft.optionIds,
                  ...(draft.custom && draft.customText.trim() ? { customText: draft.customText.trim() } : {}),
                  ...(draft.note.trim() ? { note: draft.note.trim() } : {}),
                };
              }) },
            }).catch(() => setPending(false));
          }}
        >
          {pending ? 'Sending…' : 'Answer'}
        </Button>
      </div>
    </Panel>
  );
});

/**
 * One row of the conversation, whatever kind it is.
 *
 * The whole transcript goes through here, and here is where a row stops being
 * rebuilt for nothing: everything this takes is either the item itself — a fresh
 * object only when that item changed — or a value the chat holds still.
 */
export const TranscriptRow = memo(function TranscriptRow({
  item: drawnAs,
  sessionId,
  mentions,
  onLook,
}: {
  item: TranscriptItem;
  sessionId: string;
  mentions: Mentions;
  onLook: OnLook;
}) {
  // The transcript is drawn from the chat's shape, which stands still while an
  // answer is written; the answer's own row reads its words here (bw-j29w).
  const item = useLatestItem(sessionId, drawnAs);
  switch (item.kind) {
    case 'tool':
      return <ToolRow item={item} nested={fromSubagentCall(item.parentId)} sessionId={sessionId} onLook={onLook} />;
    case 'thinking':
      return <ThinkingBlock item={item} />;
    case 'ask':
      return (
        <PermissionCard
          sessionId={sessionId}
          askId={item.id}
          title={item.title}
          toolName={item.toolName}
          options={item.options}
          question={item.question}
          allowText={item.allowText}
          secret={item.secret}
          href={item.href}
          chosen={item.chosen}
          chosenBy={item.chosenBy}
          sentBy={item.parentId}
          askedBy={item.askedBy}
        />
      );
    // Dedicated interactive renderers replace these placeholders in the two
    // visual work items. Keeping the fold exhaustive makes the provider seam
    // land independently without pretending either is a permission.
    case 'question':
      return <QuestionCard item={item} sessionId={sessionId} />;
    case 'plan':
      return <PlanProposalCard item={item} sessionId={sessionId} />;
    // Notes, asides, and the lines the SDK writes in the user's name never
    // reach here: the chat folds them into system messages before it draws, which
    // is the only shape they have.
    case 'note':
    case 'notice':
    case 'provider_message':
      return null;
    default: {
      // What Atelier sent into the chat on its own is a line, not their message.
      const automated = item.kind === 'message' ? automatedOf(item) : null;
      if (automated) return <AutomatedMessageRow id={item.id} automated={automated} full={item.text.trim()} mentions={mentions} />;
      return <MessageRow item={item} mentions={mentions} onLook={onLook} />;
    }
  }
});
