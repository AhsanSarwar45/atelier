'use client';

/**
 * The line they write in, as one CodeMirror 6 view.
 *
 * Hand-rolled for the same reason the file viewer is (`code-editor.tsx`): the
 * wrapper packages tear the view down and stand a new one up whenever a prop
 * moves, and this box is handed a new `onKeyDown` on every keystroke — the
 * command menu it consults is recomputed as they type. A view rebuilt that often
 * has no undo history, no selection and no cursor.
 *
 * ## Why it stopped being a textarea
 *
 * A textarea draws characters and nothing else, and a file reference is not
 * characters: `@src/paths.ts:12-40` is one thing the user points at, and it
 * has to LOOK like the one thing the transcript already draws for it
 * (`path-chip.tsx`). So every reference in the text is replaced by a badge
 * widget, while the document underneath stays exactly the characters they typed —
 * which is what `prompt.send` carries, byte for byte. The badge is a drawing of
 * the text, never a substitute for it.
 *
 * ## The textarea that stayed
 *
 * CodeMirror's writing surface is a `contenteditable`, and a contenteditable has
 * no `value`. Everything outside this component that reads or drives the
 * composer — the browser's own automation, and every end-to-end test in this
 * repository — asks a form control for its value. So a real textarea stays,
 * carrying `data-testid="composer"`, containing exactly the document, and using
 * exactly the same keystroke rules. It is out of sight and out of the tab
 * order, so a reader never meets it and a machine always does, and both
 * surfaces call the same two callbacks, so there is one set of rules and two
 * doors into it.
 *
 * ## What is deliberately not here
 *
 * The `@` completion menu is bw-gr8y.7's, and it arrives through `extra`:
 * `composer-files.ts` builds a CodeMirror completion source and this view is
 * handed it once, at build, and never reconfigures it. `extra` sits AHEAD of
 * the chat's own keymap, because a menu that is open owns Enter and Escape —
 * see the comment beside it below.
 */

import { forwardRef, memo, useEffect, useImperativeHandle, useLayoutEffect, useRef, type ReactNode } from 'react';

import { acceptCompletion, closeCompletion, completionStatus, moveCompletionSelection } from '@codemirror/autocomplete';
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
import { Prec, StateEffect, type EditorState, type Extension } from '@codemirror/state';
import {
  Decoration,
  EditorView,
  ViewPlugin,
  WidgetType,
  drawSelection,
  dropCursor,
  keymap,
  placeholder as placeholderText,
  runScopeHandlers,
  type DecorationSet,
  type ViewUpdate,
} from '@codemirror/view';
import { ArrowUp } from 'lucide-react';

import { FILE_BADGE_CLASS, FILE_KINDS, fileKind, type FileKind } from '@/components/file-kinds';
import { referenceBadgeElement, type Reference } from '@/components/reference-badge';
import { badgeElement } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { motionAllowed, motionDuration, reveal } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { opens as opensIt } from '@/workbench/attachment-look';
import { ExternalChange } from '@/workbench/code-editor';
import type { DraftImage } from '@/workbench/composer-attachments';
import { drawnMarks } from '@/workbench/drawn-marks';
import type { DescribeReference } from '@/workbench/reference-names';
import { findAtelierReferences, findReferences, referenceForPaste, referenceLabel, type Reference as FileReference } from '@/workbench/references';

type Insertion = 'quote' | 'edit-prompt' | 'edit-queued' | 'recall';

// Restored messages start on a new line. Only animate visible lines owned by
// this insertion, never text the user already had in the editor.
function showInsertion(editor: EditorView, start: number, action: Insertion) {
  if (!motionAllowed()) return;
  const x = action === 'recall' ? 36 : 0;
  const y = action === 'edit-prompt' ? 6 : action === 'edit-queued' ? -30 : -24;
  const duration = action === 'edit-prompt' ? motionDuration.feedback : motionDuration.move;
  if (!start) return reveal(editor.contentDOM, action, x, y, duration);
  const { doc } = editor.state;
  const from = doc.lineAt(Math.max(start, editor.viewport.from)).number;
  const end = Math.min(from + 9, doc.lineAt(editor.viewport.to).number);
  for (let n = from; n <= end; n++) {
    const { node } = editor.domAtPos(doc.line(n).from);
    const element = node instanceof Element ? node : node.parentElement;
    reveal(element?.closest('.cm-line'), action, x, y, duration);
  }
}

/** The imperative actions available to the chat. */
export interface ComposerHandle {
  focus(): void;
  cursor(): number;
  expectInsertion(text: string, action: Insertion): void;
}

/**
 * A key arriving at the form control while a menu is open is the menu's, the
 * same as it is in the drawn line: the arrows move through it, Enter picks,
 * Tab does what the open menu makes it, Escape puts it away. One rule for both
 * doors into the box.
 */
function menuKey(view: EditorView | null, event: KeyboardEvent): boolean {
  if (!view || completionStatus(view.state) !== 'active') return false;
  const { key, shiftKey: shift } = event;
  if (key === 'ArrowDown') return moveCompletionSelection(true)(view);
  if (key === 'ArrowUp') return moveCompletionSelection(false)(view);
  // Tab is whatever the open menu makes it, exactly as in the drawn line: in
  // the `@` menu it moves between the kinds, in the `/` menu it picks.
  if (key === 'Tab') return runScopeHandlers(view, event, 'editor');
  if (key === 'Enter' && !shift) return acceptCompletion(view);
  if (key === 'Escape') return closeCompletion(view);
  return false;
}

/**
 * Whether focus going to `to` leaves the box: not to the line they see, not to
 * the form control beside it, not into the menu over it.
 */
function leavesTheBox(to: EventTarget | null, view: EditorView): boolean {
  if (!(to instanceof Element)) return true;
  // The editor sits in the box's host, beside the form control (below).
  const box = view.dom.parentElement?.parentElement ?? view.dom;
  if (box.contains(to)) return false;
  return to.closest('.cm-tooltip') === null;
}

const RefreshImages = StateEffect.define<void>();

/** Whether a file reference names something on disk. */
type IsReal = (reference: FileReference) => boolean;

/** Where an icon of a given kind is fetched from, already drawn. */
type IconSource = (kind: FileKind) => Node | null;

/**
 * The badge's own classes, taken from the chip the transcript draws rather than
 * written again (`path-chip.tsx`): the composer and the transcript are showing
 * the user the same reference, and a second copy of the recipe is a second
 * chance for them to drift apart.
 */
const badgeClass = (kind: FileKind) =>
  cn(FILE_BADGE_CLASS, FILE_KINDS[kind].color);

/**
 * One badge, for both things the message input draws as one.
 *
 * A path the user typed and an image they attached are the same object to
 * them — a file, named in the line they are writing — and they were two
 * different chips: the path got the file kind's icon and colour, the image
 * got a bare primary pill with its name in it and no icon at all. Worse, the
 * image's was built manually instead of from the component, so it missed the
 * `data-slot` that exempts a chip from the coarse-pointer floor and stood
 * comically tall on a phone while staying 20px on a desktop (bw-e9p5.1).
 *
 * The only thing that still differs is whether it answers a press: an image
 * opens full size, a path is a drawing of text still being edited and must let
 * the click through to place a caret. That is the `onOpen` below and nothing
 * else — the drawing is one drawing.
 */
class FileBadge extends WidgetType {
  constructor(
    readonly label: string,
    readonly kind: FileKind,
    private readonly icon: IconSource,
    /** The image this stands for, when it stands for one. */
    readonly image?: DraftImage,
    private readonly onOpen?: (image: DraftImage) => void,
  ) {
    super();
  }

  /** Two badges are the same badge when they say the same thing. */
  eq(other: FileBadge): boolean {
    return other.label === this.label && other.kind === this.kind && other.image?.id === this.image?.id;
  }

  toDOM(): HTMLElement {
    const opens = Boolean(this.image && this.onOpen);
    const badge = badgeElement(opens ? 'button' : 'span', {
      variant: 'primary',
      appearance: 'outline',
      size: 'sm',
      shape: 'circle',
      wrap: true,
      // Selectable, like the words around it: a drag across the line takes
      // the badge with it, and its characters are what is copied.
      className: cn(badgeClass(this.kind), opens ? 'cursor-pointer' : 'cursor-default'),
    });
    if (this.image) {
      badge.setAttribute('data-testid', 'composer-image-badge');
      badge.setAttribute('data-image-id', this.image.id);
    } else {
      badge.setAttribute('data-testid', 'composer-reference');
      badge.setAttribute('data-reference', this.label);
    }
    badge.setAttribute('data-file-kind', this.kind);
    const icon = this.icon(this.kind);
    if (icon) badge.appendChild(icon);
    const words = document.createElement('span');
    words.textContent = this.label;
    badge.appendChild(words);
    if (opens) badge.onclick = () => this.onOpen!(this.image!);
    return badge;
  }

  /**
   * An image's badge is a control and takes its own press; a path's is a
   * drawing of text the user is still editing, so the editor takes every
   * event on it: a press places the caret, a copy copies its characters.
   */
  ignoreEvent(): boolean {
    return Boolean(this.image && this.onOpen);
  }
}

/**
 * A card, a chat or a skill named in the line, as the badge a sent message
 * draws for it (`reference-badge.tsx`, bw-mi3s.1). A drawing of text still
 * being edited, like a path's: the editor takes every event on it.
 */
class AtelierBadge extends WidgetType {
  private readonly key: string;

  constructor(readonly reference: Reference) {
    super();
    this.key = JSON.stringify(reference);
  }

  eq(other: AtelierBadge): boolean {
    return other.key === this.key;
  }

  toDOM(): HTMLElement {
    return referenceBadgeElement(this.reference);
  }

  ignoreEvent(): boolean {
    return false;
  }
}

/**
 * Where a reference to one of Atelier's things is drawn as a badge: everywhere
 * but at the very end of the line with the caret after it, which is where it is
 * still being typed. `@chat:ab` on its way to `@chat:abc123` is words until
 * the writer moves on; anywhere else it is one atomic badge, and Backspace takes
 * all of it, the same as a file's.
 */
function stillTyped(state: EditorState, ref: { end: number }): boolean {
  const { empty, head } = state.selection.main;
  return empty && head === ref.end && ref.end === state.doc.length;
}

function atelierBadges(state: EditorState, describe: DescribeReference | undefined) {
  if (!describe) return [];
  const text = state.doc.toString();
  return findAtelierReferences(text)
    .filter((ref) => !stillTyped(state, ref))
    .map((ref) => Decoration.replace({ widget: new AtelierBadge(describe(ref.kind, ref.id)) }).range(ref.start, ref.end));
}

/**
 * Every reference in the document, as a badge over exactly its characters. A
 * file's is deferred while the `@` menu is open on it, since then it is still
 * being typed: `@z` on its way to a name was drawn as a badge for a file called
 * `z`. One pasted whole opens no menu and is drawn at once. And one that names
 * nothing on disk is never a badge: `@skill` left behind by Backspace is words.
 */
function badges(state: EditorState, icon: IconSource, image: (id: string) => DraftImage | undefined, onOpen: (image: DraftImage) => void, describe: () => DescribeReference | undefined, isReal: IsReal): DecorationSet {
  const text = state.doc.toString();
  const menuOpen = completionStatus(state) !== null;
  const references = findReferences(text).filter((ref) => isReal(ref) && !(menuOpen && stillTyped(state, ref))).map((ref) =>
      Decoration.replace({ widget: new FileBadge(referenceLabel(ref), fileKind(ref.path), icon) }).range(
        ref.start,
        ref.end,
      ),
    );
  const images = Array.from(text.matchAll(/\[\[atelier-image:([a-zA-Z0-9_-]+)\]\]/g)).flatMap((match) => {
    const found = image(match[1]!);
    if (!found || match.index === undefined) return [];
    const kind = fileKind(found.alt);
    // A press opens what there is something to open: an image, a video, a
    // recording, a PDF, a file of words. An archive has nothing a browser can
    // show, so its badge lets the click through to place a caret instead of
    // opening an empty box (`attachment-look.ts`).
    const press = opensIt(found) ? onOpen : undefined;
    return [Decoration.replace({ widget: new FileBadge(found.alt, kind, icon, found, press) }).range(match.index, match.index + match[0].length)];
  });
  return Decoration.set([...references, ...images, ...atelierBadges(state, describe())], true);
}

/**
 * The badges, kept current, and treated as single characters.
 *
 * Atomic is the second half of the promise: a badge stands for a whole
 * reference, so the cursor may not land in the middle of one and Backspace at
 * the end of one takes all of it. Without that, deleting a badge would eat one
 * character of a path that is no longer on screen to be read.
 */
function referenceBadges(icon: IconSource, image: (id: string) => DraftImage | undefined, onOpen: (image: DraftImage) => void, describe: () => DescribeReference | undefined, isReal: IsReal): Extension {
  const drawn = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;

      constructor(view: EditorView) {
        this.decorations = badges(view.state, icon, image, onOpen, describe, isReal);
      }

      update(update: ViewUpdate) {
        if (update.docChanged || update.selectionSet || completionStatus(update.startState) !== completionStatus(update.state) || update.transactions.some((transaction) => transaction.effects.some((effect) => effect.is(RefreshImages)))) {
          this.decorations = badges(update.state, icon, image, onOpen, describe, isReal);
        }
      }
    },
    { decorations: (plugin) => plugin.decorations },
  );
  return [drawn, EditorView.atomicRanges.of((view) => view.plugin(drawn)?.decorations ?? Decoration.none)];
}

/**
 * The view, writing through a plain `contenteditable` on every phone.
 *
 * On Android Chrome, CodeMirror writes through the browser's EditContext
 * instead, and there the phone's own text menu does not know where the box
 * ends: a long press, then Select all, selected every word on the page rather
 * than what they had typed (bw-drvtr.1). A `contenteditable` is an editing host
 * the browser keeps a select-all inside, which is what every other phone
 * already gets. Set on this view's class alone, so the file editor is untouched.
 */
class ComposerView extends EditorView {
  // Read by CodeMirror off `view.constructor`; not in its published types.
  static EDIT_CONTEXT = false;
}

/**
 * The box's own look. Everything it wears is the frame's — no border, no
 * background and no shadow of its own — and it grows with what is written until
 * it would start taking the conversation's room.
 */
const composerTheme = EditorView.theme({
  '&': {
    backgroundColor: 'transparent',
    color: 'inherit',
    // 16px, and not a pixel under. Safari on an iPhone zooms the whole page in
    // when a control smaller than this takes focus, and never zooms back out —
    // so tapping the message input threw the layout sideways and read as the box
    // being broken (bw-ad3r.8).
    fontSize: '16px',
  },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': {
    fontFamily: 'inherit',
    lineHeight: '1.5rem',
    // The caret can extend one pixel past a wrapped line. A horizontal
    // scrollbar would change the height after CodeMirror measures it.
    overflowX: 'hidden',
    overflowY: 'auto',
    maxHeight: '14rem',
  },
  '.cm-content': {
    padding: '0',
  },
  '.cm-line': { padding: '0' },
  '.cm-placeholder': { color: 'hsl(var(--muted-foreground))' },
});

export interface ComposerEditorProps {
  /** What is written. Changing it from outside replaces the document. */
  value: string;
  /** Called for every edit they make; never for a line put back by the app. */
  onChange: (text: string) => void;
  /**
   * Every keystroke, before anything else sees it. Returning true means the
   * chat took it — Enter that sent, Escape that recalled — and it goes no
   * further.
   */
  /** Every modifier the chat's reading needs: Enter holds, Cmd/Ctrl+Enter pushes. */
  onKey: (event: { key: string; shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => boolean;
  /** Files arriving by paste or by drop; both are the chat's to absorb. */
  onFiles: (files: File[], at: number, source: 'paste' | 'drop') => void;
  images?: DraftImage[];
  onOpenImage?: (image: DraftImage) => void;
  placeholder?: string;
  /** The input's name for a screen reader. */
  label?: string;
  /** bw-gr8y.7's seam: read once, when the view is built. */
  extra?: Extension;
  /**
   * What a card, a chat or a skill named in the line is drawn as. A new one
   * redraws the badges — a card's status moved, a chat's name arrived.
   */
  describe?: DescribeReference;
  /**
   * Whether a file reference names something on disk. Only those are badges;
   * a new answer redraws them. Without it every reference counts.
   */
  isReal?: IsReal;
  className?: string;
  /** The form control's test id. A second box on the page needs a name of its own. */
  testId?: string;
}

/** Every file kind's icon, drawn once rather than again on every keystroke. */
const FileKindIcons = memo(function FileKindIcons() {
  return (
    <>
      {(Object.keys(FILE_KINDS) as FileKind[]).map((kind) => {
        const Icon = FILE_KINDS[kind].icon;
        return <Icon key={kind} data-icon-kind={kind} className="mr-0.5 h-3 w-3 shrink-0" />;
      })}
    </>
  );
});

export const ComposerEditor = forwardRef<ComposerHandle, ComposerEditorProps>(function ComposerEditor(
  { value, onChange, onKey, onFiles, images = [], onOpenImage = () => {}, placeholder, label = 'Message', extra, describe, isReal, className, testId = 'composer' },
  ref,
) {
  const host = useRef<HTMLDivElement | null>(null);
  const icons = useRef<HTMLDivElement | null>(null);
  const view = useRef<EditorView | null>(null);
  const insertion = useRef<{ text: string; action: Insertion }>();

  // Read through refs so that a parent which rebuilds its handlers every
  // keystroke — this one does, because the `/` menu is recomputed as they type —
  // does not rebuild the editor with them.
  const changed = useRef(onChange);
  const keyed = useRef(onKey);
  const filed = useRef(onFiles);
  const latestImages = useRef(images);
  const openImage = useRef(onOpenImage);
  changed.current = onChange;
  keyed.current = onKey;
  filed.current = onFiles;
  latestImages.current = images;
  openImage.current = onOpenImage;
  const described = useRef(describe);
  described.current = describe;
  const real = useRef(isReal);
  real.current = isReal;

  // Built once; the props at that moment are the starting state.
  const opening = useRef({ value, placeholder, label, extra });
  opening.current = view.current ? opening.current : { value, placeholder, label, extra };

  useLayoutEffect(() => {
    const parent = host.current;
    if (!parent) return;

    const start = opening.current;
    const editor = new ComposerView({
      doc: start.value,
      // At the end of the existing text: a draft they left in this chat is
      // one they are going on with, not one they are about to type in front of.
      selection: { anchor: start.value.length },
      parent,
      extensions: [
        history(),
        drawSelection(),
        dropCursor(),
        // Both of the above draw a caret of their own instead of the browser's,
        // and drawSelection() draws the band under selected text too; none of
        // them knows what colour this app's ink is. drawn-marks.ts is where
        // that is answered, once, for this box and for the Files tab's editor
        // together (bw-axtp.1, bw-axtp.3).
        drawnMarks,
        EditorView.lineWrapping,
        placeholderText(start.placeholder ?? ''),
        // A placeholder is no name for a screen reader.
        EditorView.contentAttributes.of({ 'aria-label': start.label }),
        composerTheme,
        // The kind's icon is cloned out of the hidden row below rather than
        // built here: the icons are React components, and a widget is plain
        // DOM. One drawing of each kind, cloned as often as it is needed.
        referenceBadges(
          (kind) => icons.current?.querySelector(`[data-icon-kind="${kind}"]`)?.cloneNode(true) ?? null,
          (id) => latestImages.current.find((image) => image.id === id),
          (image) => openImage.current(image),
          () => described.current,
          (reference) => real.current?.(reference) ?? true,
        ),
        // Ahead of the chat's own answer to a key, because bw-gr8y.7's `@` menu
        // lives in here: while that menu is open, Enter picks a file and Escape
        // shuts the menu, and neither may reach the chat's Enter-sends and
        // Escape-recalls. Every handler it installs stands down when no menu is
        // open, so the ordinary keystroke still falls through to the line below.
        start.extra ?? [],
        // Ahead of everything else, including Enter and Escape: the chat's
        // answer to a key is the first answer, not a fallback after
        // CodeMirror's own.
        Prec.highest(keymap.of([{ any: (_view, event) => keyed.current(event) }])),
        keymap.of([...defaultKeymap, ...historyKeymap]),
        EditorView.domEventHandlers({
          blur: (event, editorView) => {
            if (!leavesTheBox(event.relatedTarget, editorView)) return false;
            closeCompletion(editorView);
            return false;
          },
          // Images are taken and the event is left alone, so pasted TEXT still
          // lands in the box the ordinary way.
          paste: (event, editorView) => {
            // A card or a chat of this app, copied from the address bar, goes in
            // as the reference it names (bw-mi3s.5); so does a reference copied
            // whole, such as the sidebar's Copy ID (bw-93pyq).
            const named = referenceForPaste(event.clipboardData?.getData('text/plain') ?? '', window.location.origin);
            if (named && !event.clipboardData?.files.length) {
              const { from, to } = editorView.state.selection.main;
              const insert = named + ' ';
              editorView.dispatch({
                changes: { from, to, insert },
                selection: { anchor: from + insert.length },
                userEvent: 'input.paste',
              });
              return true;
            }
            filed.current(Array.from(event.clipboardData?.files ?? []), editorView.state.selection.main.head, 'paste');
            return false;
          },
          drop: (event, editorView) => {
            event.preventDefault();
            const at = editorView.posAtCoords({ x: event.clientX, y: event.clientY }) ?? editorView.state.selection.main.head;
            filed.current(Array.from(event.dataTransfer?.files ?? []), at, 'drop');
            return true;
          },
        }),
        EditorView.updateListener.of((update) => {
          if (!update.docChanged) return;
          if (update.transactions.some((t) => t.annotation(ExternalChange))) return;
          changed.current(update.state.doc.toString());
        }),
      ],
    });
    view.current = editor;
    return () => {
      editor.destroy();
      view.current = null;
    };
  }, []);

  // A line put back by the app — a refused send, a recalled prompt, a command
  // picked from the menu, the box emptied on send — says who did it, so it does
  // not come back out as something they typed.
  useLayoutEffect(() => {
    const editor = view.current;
    const pending = insertion.current;
    insertion.current = undefined;
    if (!editor || editor.state.doc.toString() === value) return;
    editor.dispatch({
      changes: { from: 0, to: editor.state.doc.length, insert: value },
      selection: { anchor: value.length },
      annotations: ExternalChange.of(true),
    });
    if (pending?.text && value.endsWith(pending.text)) {
      showInsertion(editor, value.length - pending.text.length, pending.action);
    }
  }, [value]);

  useEffect(() => { view.current?.dispatch({ effects: RefreshImages.of() }); }, [images, describe, isReal]);

  useImperativeHandle(ref, () => ({
    expectInsertion: (text, action) => { insertion.current = { text, action }; },
    focus: () => view.current?.focus(),
    cursor: () => view.current?.state.selection.main.head ?? value.length,
  }), [value]);

  return (
    <div className={cn('relative', className)}>
      <div ref={host} />
      {/* One drawing of each file kind, off the page, so a badge can clone the
          icon its kind wears without this file knowing how to draw one. */}
      <div ref={icons} aria-hidden="true" className="hidden">
        <FileKindIcons />
      </div>
      {/* The document as a form control: what has a `value`, and what a machine
          types into. Out of sight rather than `display: none`, because a
          control that is not laid out is one a machine cannot type into
          either — and hidden from assistive technology too, since the drawn
          line above is the one composer a reader is offered. */}
      <textarea
        data-testid={testId}
        aria-hidden="true"
        tabIndex={-1}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (menuKey(view.current, e.nativeEvent) || onKey(e)) e.preventDefault();
        }}
        onPaste={(e) => {
          const named = referenceForPaste(e.clipboardData.getData('text/plain'), window.location.origin);
          if (named && !e.clipboardData.files.length) {
            e.preventDefault();
            const box = e.currentTarget;
            const insert = named + ' ';
            onChange(value.slice(0, box.selectionStart) + insert + value.slice(box.selectionEnd));
            return;
          }
          onFiles(Array.from(e.clipboardData.files), value.length, 'paste');
        }}
        onDrop={(e) => {
          e.preventDefault();
          onFiles(Array.from(e.dataTransfer.files), value.length, 'drop');
        }}
        className="sr-only"
      />
    </div>
  );
});

/**
 * The frame every message input sits in: the chat's own, and the one in a
 * subagent's pane. One drawing, so the two never read as different controls.
 */
export function ComposerFrame({
  testId,
  className,
  children,
}: {
  testId?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <Panel
      tone="overlay"
      inset="none"
      data-testid={testId}
      className={cn(
        'mx-auto w-full max-w-[110ch] px-4 py-3 shadow-sm transition-colors',
        'focus-within:border-primary/60 focus-within:ring-1 focus-within:ring-primary/30',
        className,
      )}
    >
      {children}
    </Panel>
  );
}

/** The round send button at the end of a message input's row. */
export function SendButton({
  motionRef,
  testId = 'send-button',
  disabled,
  onClick,
}: {
  motionRef?: React.Ref<HTMLButtonElement>;
  testId?: string;
  disabled: boolean;
  onClick: () => void;
}) {
  return (
    <Button
      variant="primary"
      mode="icon"
      size="sm"
      ref={motionRef}
      aria-label="Send"
      data-testid={testId}
      radius="full"
      onClick={onClick}
      disabled={disabled}
    >
      <ArrowUp className="h-4 w-4" />
    </Button>
  );
}
