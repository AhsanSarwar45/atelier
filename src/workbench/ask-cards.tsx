/**
 * The cards a chat's agent asks with: a tool permission, a question and a
 * proposed plan. Each is drawn where the agent asked, in the transcript, and,
 * for its pin above the composer, with the same answers in the pins' layout
 * (`pin-row.tsx`).
 *
 * Drawn only through `decisions.tsx`.
 */
'use client';

import { memo, useContext, useId, useState, type ReactNode } from 'react';

import { ChevronRight } from 'lucide-react';

import { MarkdownBody } from '@/components/markdown-body';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { RadioGroup, RadioGroupItem, RadioGroupOption } from '@/components/ui/radio-group';
import { Row } from '@/components/ui/row';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { ChatMotion, useArrival } from '@/workbench/chat-motion';
import motion from '@/workbench/chat-motion.module.css';
import { ItemStamp, StampedLine, timestampOf } from '@/workbench/item-time';
import { PinActions, PinRow } from '@/workbench/pin-row';
import type { AskOption, WbpCommand } from '@/workbench/protocol';
import { ANSWERED_BY_APP, NOBODY_ANSWERED, refuses } from '@/workbench/protocol';
import { sendCommand, type TranscriptItem } from '@/workbench/use-session';

/** An open card's frame. A pin has its own, and has already said the title. */
function OpenCard({ pinned, children, ...card }: { pinned: boolean; children: ReactNode; 'data-testid': string } & Record<`data-${string}`, string | undefined>) {
  if (pinned) return <div data-testid="pin-answers">{children}</div>;
  return <Panel tone="attention" inset="md" {...card}>{children}</Panel>;
}

/**
 * Some agents name a permission after the whole command, with any file written
 * into it. A name longer than this is not one that an agent chose.
 */
const LONGEST_NAME = 160;
const isLong = (title: string) => title.length > LONGEST_NAME || title.includes('\n');
const firstLine = (title: string) => title.trim().split('\n', 1)[0];

/**
 * What a permission is for, no taller than a command's output. A command is
 * shown as it was sent. In any other text of several lines, the first is a
 * sentence and the others are the files and commands.
 */
function AskedFor({ title, toolName }: { title: string; toolName: string }) {
  const [sentence, ...lines] = title.split('\n');
  if (isLong(title) && (title === toolName || lines.length === 0)) {
    return (
      <Panel inset="none" className="max-h-72 overflow-auto">
        <pre data-testid="permission-asked-for" className="whitespace-pre-wrap px-2 py-1.5 font-mono text-xs leading-relaxed text-muted-foreground [overflow-wrap:anywhere]">{title}</pre>
      </Panel>
    );
  }
  if (lines.length === 0) return <div className="break-all font-mono text-xs text-muted-foreground">{title}</div>;
  return (
    <div className="space-y-1 text-muted-foreground">
      <p className="text-sm">{sentence}</p>
      <div className="max-h-72 overflow-auto whitespace-pre-wrap font-mono text-xs [overflow-wrap:anywhere]">{lines.join('\n')}</div>
    </div>
  );
}

/** What an answered permission says: one line, which opens where the text is long. */
function Settled({ confirmation, answered, title, toolName, at }: { confirmation?: string; answered: string; title: string; toolName: string; at?: number | null }) {
  const [open, setOpen] = useState(false);
  const label = useArrival<HTMLSpanElement>('confirmed', confirmation);
  const answer = <span ref={label} data-testid="permission-resolved" className="inline-block font-medium text-foreground">{answered}</span>;
  if (!isLong(title)) {
    return (
      <div className="flex items-baseline justify-between gap-2">
        <div className="min-w-0 [overflow-wrap:anywhere]">{answer}{' · '}{title}</div>
        <ItemStamp at={at} />
      </div>
    );
  }
  return (
    <>
      <StampedLine at={at}>
        {(time) => (
          <Row look="quiet" gap="md" inset="none" data-reach="row" aria-expanded={open} onClick={() => setOpen(!open)}>
            <ChevronRight className={cn('size-3 shrink-0 transition-transform', open && 'rotate-90')} aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate">{answer}{' · '}{firstLine(title.includes('\n') ? toolName : title)}</span>
            {time}
          </Row>
        )}
      </StampedLine>
      {open && <div className="mt-2"><AskedFor title={title} toolName={toolName} /></div>}
    </>
  );
}

/** A longer answer may not fit its button. */
const LONGEST_LABEL = 80;

/** What an answer's button leaves out: how far it reaches, or the end of a long label. */
function reach({ label, description = label.length > LONGEST_LABEL ? label : undefined }: AskOption) {
  return description && <span className="line-clamp-6 [overflow-wrap:anywhere]">{description}</span>;
}

/** Sends a card's answer. A failure is kept until the next attempt. */
function useAnswer() {
  const feedback = useContext(ChatMotion);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const send = (answer: WbpCommand) => {
    setSending(true);
    setError(null);
    // The card is redrawn as answered when the answer arrives in the chat.
    // Pinned and transcript cards can answer the same request. Only the
    // matching resolved label in the transcript claims this feedback.
    const key = answer.type === 'ask.answer' ? `ask:${answer.askId}`
      : answer.type === 'question.answer' ? `question:${answer.requestId}` : undefined;
    const cancel = key ? feedback?.expect('confirmed', key) : undefined;
    sendCommand(answer).catch((reason: unknown) => {
      cancel?.();
      setError(reason instanceof Error ? reason.message : String(reason));
      setSending(false);
    });
  };
  return { sending, error, send };
}

/** Why an answer was not sent. */
function AnswerError({ children }: { children: string | null }) {
  return children && <p role="alert" className="text-sm text-danger [overflow-wrap:anywhere]">{children}</p>;
}

/**
 * The pin of a merge the chat asks for with `@merge` while the target branch
 * has uncommitted changes. A task's merge is answered on the task.
 */
export function MergeRequestPin({ request, sessionId, says }: { request: { id: string; branch: string }; sessionId: string; says: string }) {
  const { sending, error, send } = useAnswer();
  const warning = useId();
  const answer = (allow: boolean) => send({ type: 'merge.answer', sessionId, requestId: request.id, allow });
  return (
    <PinRow
      says={says}
      detail={
        <span id={warning}>
          <span className="text-foreground">Branch <bdi className="font-mono font-medium">{request.branch}</bdi> has uncommitted changes.</span>{' '}
          The agent will preserve them while merging.
        </span>
      }
      actions={
        <>
          <Button type="button" size="sm" aria-describedby={warning} disabled={sending} onClick={() => answer(true)}>Allow merge</Button>
          <Button type="button" size="sm" variant="outline" disabled={sending} onClick={() => answer(false)}>Deny</Button>
        </>
      }
    >
      <AnswerError>{error}</AnswerError>
    </PinRow>
  );
}

/** What sends an answer, where every pin has its answers when it is in one. */
function Footer({ pinned, error, leading, children }: { pinned: boolean; error: string | null; leading?: ReactNode; children: ReactNode }) {
  return (
    <div className="mt-3 space-y-2">
      <AnswerError>{error}</AnswerError>
      {pinned ? (
        <PinActions>{children}</PinActions>
      ) : (
        <div className={cn('flex items-center gap-2', leading ? 'justify-between' : 'justify-end')}>
          {leading}
          {children}
        </div>
      )}
    </div>
  );
}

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
  reason,
  chosen,
  chosenBy,
  sentBy,
  askedBy,
  says,
  at,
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
  /** Why the agent needs it, in its own words. */
  reason?: string;
  chosen: string | null;
  chosenBy?: typeof ANSWERED_BY_APP;
  sentBy?: string | null;
  askedBy?: string | null;
  /** Drawn as a pin that says this. */
  says?: string;
  at?: number | null;
}) {
  const { sending, error, send } = useAnswer();
  const [answer, setAnswer] = useState('');
  // What it says about who is asking. A brief where the row had one, and the
  // plain fact where it did not: either way the user is told this is not the
  // agent they are talking to.
  const raisedBy = sentBy ? askedBy || 'a subagent of this chat' : null;

  if (chosen) {
    // What was chosen is an option id in the agent's own vocabulary — one
    // refuses with "reject", another with something else — so the id is no
    // use for telling a refusal from a permission. Its kind is the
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
        <Settled confirmation={chosenBy || chosen === NOBODY_ANSWERED ? undefined : `ask:${askId}`} answered={answered} title={title} toolName={toolName} at={at} />
      </Panel>
    );
  }

  const from = raisedBy && (
    <Tooltip label={raisedBy}>
      <div data-testid="permission-asked-by" className="mb-1 truncate text-xs text-muted-foreground">
        Asked by {raisedBy}
      </div>
    </Tooltip>
  );
  // Only when it says something the title did not. An ACP permission
  // request carries one human sentence for the call — "Edit notes.txt" —
  // and it arrives as both the name and the detail, so the card asked
  // "Allow Edit notes.txt?" and then repeated "Edit notes.txt" underneath
  // it in mono, as though the second line were the file it was about
  // (bw-t26l.20). Agents that do send a bare tool name still get both, and a
  // long name is asked by its first line. A pin stands beside the card that
  // shows the rest.
  const pinned = says !== undefined;
  const long = isLong(toolName);
  const detail = (title !== toolName || (long && !pinned)) && <AskedFor title={title} toolName={toolName} />;
  const why = reason && <p className={cn('text-sm text-muted-foreground [overflow-wrap:anywhere]', long ? 'mt-2' : 'mt-0.5')}>{reason}</p>;
  const asked = long ? firstLine(toolName) : toolName;
  const link = href && (
    <p className="mt-2 break-all text-xs">
      <Button mode="link" underlined="solid" size="inherit" asChild>
        <a href={href} target="_blank" rel="noreferrer">Open {href}</a>
      </Button>
    </p>
  );
  const buttons = options.map((o) => (
    <Tooltip key={o.id} label={reach(o)}>
      <Button
        size="sm"
        // An agent's own answer can name a whole command. The card shows that
        // command in full, so the button stays a button: two short lines at most.
        autoHeight
        className="max-w-[min(20rem,100%)] whitespace-normal py-1 text-left"
        // The refusal is drawn as the quiet one. Asking whether the kind
        // was "deny" was asking about a word ACP does not use, so on every
        // real card the No button came out styled exactly like the Yes
        // beside it — the two answers to the question offered with equal
        // weight (bw-t26l.20).
        variant={refuses(o.kind) ? 'outline' : o.kind === 'allow_always' ? 'secondary' : 'primary'}
        disabled={sending}
        data-testid={`permission-${o.id}`}
        // The option's id is the agent's own word — one says "allow-once",
        // another says something else — while its ACP
        // kind is the protocol's, and the same for every agent. Both are on
        // the button so anything looking for "the one that allows" can ask
        // for the kind rather than guess at a vocabulary (bw-t26l.20).
        data-ask-kind={o.kind}
        onClick={() => send({ type: 'ask.answer', sessionId, askId, optionId: o.id })}
      >
        <span className="line-clamp-2 [overflow-wrap:anywhere]">{o.label}</span>
      </Button>
    </Tooltip>
  ));
  const typed = allowText && (
    <form
      className="flex min-w-64 flex-1 gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (!answer.trim() || sending) return;
        send({ type: 'ask.answer', sessionId, askId, optionId: 'text', value: answer });
      }}
    >
      <Input
        type={secret ? 'password' : 'text'}
        value={answer}
        onChange={(event) => setAnswer(event.target.value)}
        disabled={sending}
        aria-label="Answer"
        className="min-w-0 flex-1"
      />
      <Button type="submit" size="sm" disabled={!answer.trim() || sending}>Answer</Button>
    </form>
  );

  if (pinned) {
    return (
      <PinRow says={says} detail={(from || detail || why || link) && <>{from}{detail}{why}{link}</>} actions={buttons.length > 0 && buttons}>
        {typed && <div className="flex">{typed}</div>}
        <AnswerError>{error}</AnswerError>
      </PinRow>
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
      {from}
      <div className="flex items-baseline justify-between gap-2">
        <div data-testid="permission-title" className={cn('text-sm font-medium text-foreground', long && 'line-clamp-2 [overflow-wrap:anywhere]')}>{question ? asked : `Allow ${asked}?`}</div>
        <ItemStamp at={at} />
      </div>
      {detail && <div className={long ? 'mt-2' : 'mt-0.5'}>{detail}</div>}
      {why}
      {link}
      <div className="mt-3 flex flex-wrap gap-2">
        {buttons}
        {typed}
      </div>
      {error && <div className="mt-2"><AnswerError>{error}</AnswerError></div>}
    </Panel>
  );
});

export const PlanProposalCard = memo(function PlanProposalCard({
  item,
  sessionId,
  pinned = false,
}: {
  item: Extract<TranscriptItem, { kind: 'plan' }>;
  sessionId: string;
  pinned?: boolean;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  const [feedback, setFeedback] = useState('');
  const { sending, error, send } = useAnswer();
  const action = item.actions.find((candidate) => candidate.id === selected) ?? null;
  const at = pinned ? null : timestampOf(item);

  if (item.status === 'proposed' && item.actions.length === 0) {
    return (
      <Panel data-testid="plan-card" data-plan-state="published" className="space-y-3">
        <div className="flex items-baseline justify-between gap-2">
          <div className="text-sm font-medium text-foreground">Plan</div>
          <ItemStamp at={at} />
        </div>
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
          <div className="flex items-center gap-2">
            <Badge variant="secondary">{item.status === 'changes_requested' ? 'Changes requested' : item.status}</Badge>
            <ItemStamp at={at} />
          </div>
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
    <OpenCard pinned={pinned} data-testid="plan-card" data-plan-state="proposed">
      {!pinned && (
        <div className="flex items-baseline justify-between gap-2">
          <div className="text-sm font-medium text-foreground">Proposed plan</div>
          <ItemStamp at={at} />
        </div>
      )}
      <Panel tone="nested" inset="md" className={cn(!pinned && 'mt-3')}>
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
      <Footer pinned={pinned} error={error}>
        <Button
          size="sm"
          disabled={!action || sending || (action.acceptsFeedback === true && !feedback.trim())}
          onClick={() => {
            if (!action) return;
            send({
              type: 'plan.respond', sessionId, proposalId: item.id,
              response: { actionId: action.id, ...(feedback.trim() ? { feedback: feedback.trim() } : {}) },
            });
          }}
        >
          {sending ? 'Sending…' : 'Continue'}
        </Button>
      </Footer>
    </OpenCard>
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
  pinned = false,
}: {
  item: Extract<TranscriptItem, { kind: 'question' }>;
  sessionId: string;
  pinned?: boolean;
}) {
  const [drafts, setDrafts] = useState<Record<string, DraftQuestionAnswer>>(() => Object.fromEntries(
    item.questions.map((question) => [question.id, {
      optionIds: [], custom: question.selection === 'text', customText: '', note: '', noteOpen: false,
    }]),
  ));
  const { sending, error, send } = useAnswer();
  const confirmed = useArrival('confirmed', item.answers && !pinned ? `question:${item.id}` : undefined);
  const change = (questionId: string, update: (draft: DraftQuestionAnswer) => DraftQuestionAnswer) => {
    setDrafts((current) => ({ ...current, [questionId]: update(current[questionId]!) }));
  };
  const complete = item.questions.every((question) => {
    const draft = drafts[question.id]!;
    if (question.selection === 'text') return Boolean(draft.customText.trim());
    if (draft.custom && !draft.customText.trim()) return false;
    return draft.optionIds.length > 0 || (draft.custom && Boolean(draft.customText.trim()));
  });

  const at = pinned ? null : timestampOf(item);

  if (item.unanswered && !item.answers) {
    return (
      <Panel data-testid="question-card" data-question-state="resolved" className="space-y-2">
        <div className="flex items-baseline justify-between gap-2">
          <div className="text-sm font-medium text-foreground">Not answered</div>
          <ItemStamp at={at} />
        </div>
        {item.questions.map((question) => (
          <div key={question.id} className="text-sm font-medium text-muted-foreground">{question.header}</div>
        ))}
      </Panel>
    );
  }

  if (item.answers) {
    return (
      <Panel data-testid="question-card" data-question-state="resolved" className="space-y-2">
        <div className="flex items-baseline justify-between gap-2">
          <div ref={confirmed} className="text-sm font-medium text-foreground">Answered</div>
          <ItemStamp at={at} />
        </div>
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
    <OpenCard pinned={pinned} data-testid="question-card" data-question-state="open">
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
                motion.answer, 'flex cursor-pointer items-start gap-3',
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
            <Panel tone={draft.custom ? 'accent' : 'default'} className={cn(motion.answer, 'flex items-start gap-3', !single && 'mt-2')}>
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
              {/* The pin has said the only question's heading already. */}
              <legend className={cn('text-sm font-semibold text-foreground', pinned && item.questions.length === 1 && 'sr-only')}>{question.header}</legend>
              {question.prompt !== question.header && <div className="mt-1 text-sm text-muted-foreground">{question.prompt}</div>}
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
                  className={cn('mt-2 min-h-20', motion.note)}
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
      <Footer pinned={pinned} error={error} leading={pinned ? undefined : <ItemStamp at={at} />}>
        <Button
          size="sm"
          disabled={!complete || sending}
          onClick={() => {
            send({
              type: 'question.answer', sessionId, requestId: item.id,
              response: { answers: item.questions.map((question) => {
                const draft = drafts[question.id]!;
                return {
                  questionId: question.id, optionIds: draft.optionIds,
                  ...(draft.custom && draft.customText.trim() ? { customText: draft.customText.trim() } : {}),
                  ...(draft.note.trim() ? { note: draft.note.trim() } : {}),
                };
              }) },
            });
          }}
        >
          {sending ? 'Sending…' : 'Answer'}
        </Button>
      </Footer>
    </OpenCard>
  );
});
