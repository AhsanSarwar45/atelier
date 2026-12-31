/**
 * The one part in this app that turns written text into a page.
 *
 * Card fields and chat messages both come through here, so a heading, a table,
 * a fenced block or an address looks the same wherever it was written. There is
 * no second renderer; a place that needs different spacing passes `tight`, and
 * a document that may carry HTML of its own, such as a README, passes `html`.
 */
import { isValidElement, memo, useEffect, useMemo, useRef, useState, type ClipboardEvent, type ComponentPropsWithoutRef, type ReactNode } from "react";

import {
  Check,
  CircleDot,
  Copy,
  GitCommitHorizontal,
  GitPullRequest,
  Globe2,
  type LucideIcon,
} from "lucide-react";
import ReactMarkdown, { type Components, type Options } from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import rehypeRaw from "rehype-raw";
import rehypeSanitize from "rehype-sanitize";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";

import "highlight.js/styles/github-dark.css";

import { FILE_BADGE_CLASS, FILE_KINDS, fileKind } from "@/components/file-kinds";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tooltip } from "@/components/ui/tooltip";
import { toast } from "@/hooks/use-toast";
import { isTouchScreen } from "@/hooks/use-touch-screen";
import { COPY_REFUSED, copyText } from "@/lib/clipboard";
import { selectionWithAddresses } from "@/lib/copied-selection";
import { DOCUMENT_SCHEMA, hasImage, rehypePlaceholders } from "@/lib/document-html";
import { accent, animateAction } from "@/lib/interaction-motion";
import { cn } from "@/lib/utils";
import { rehypeMentions, type Piece } from "@/workbench/mentions";
import { usePathActions } from "@/workbench/path-menu";
import { resolvePath } from "@/workbench/paths";
import { peelLines, type AtelierKind } from "@/workbench/references";

/**
 * What a name written in the words should become. Absent — everywhere but a
 * chat — the text is drawn exactly as it always was (bw-4wcd.3).
 */
export interface Mentions {
  /** The text, split into plain words and the things in it that open. */
  split: (text: string) => Piece[];
  /** A possible Git reference, with the original Markdown as its fallback. */
  git?: (name: string, original: ReactNode) => ReactNode;
  /**
   * A file named in the words, drawn as the user wrote it (bw-khe.13).
   *
   * Everything a message names is a file the same way, fenced blocks and inline
   * code included (bw-1e2e.1) — but one named inside code is told so, because
   * nothing inside code is drawn as a badge (bw-lolf.1).
   */
  path?: (
    absolute: string,
    raw: string,
    line: number | null,
    /** The last line, when the words named a range — `@src/a.ts:3-9`. */
    endLine: number | null,
    /** Whether it was written inside code, fenced or inline. */
    inCode: boolean,
  ) => ReactNode;
  /**
   * The nth file attached to this message, drawn as the chip the message input
   * gave it, in the place it was attached. Nothing, and the marker the sender
   * wrote is simply not there to be seen (bw-oamr.4).
   */
  attachment?: (index: number) => ReactNode;
  /**
   * A chat, a skill, a diff or a task named as a reference — `@chat:…`,
   * `@skill:…` — drawn as the one reference badge (bw-mi3s.1).
   */
  reference?: (kind: AtelierKind, id: string) => ReactNode;
  /** A position in what the page plays, as it was written. */
  time?: (seconds: number, text: string) => ReactNode;
}

/**
 * Copying a stretch of a message gives back what was written. A chip draws a
 * label — `a.ts` for `@src/a.ts:3-9`, `standup` for `@skill:standup` — and the
 * browser copied the label, on a line of its own, so a pasted message lost
 * every reference in it. Each chip carries what it stands for in `data-copy`
 * (`mentions.ts`), and this puts that back in its place.
 *
 * A copy made on a phone also carries each link's address in the plain text,
 * and the HTML beside it (`copied-selection.ts`).
 */
export function copyWritten(event: ClipboardEvent<HTMLElement>): void {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed) return;
  if (isTouchScreen()) {
    const ranges = Array.from({ length: selection.rangeCount }, (_, at) => selection.getRangeAt(at));
    const written = selectionWithAddresses(ranges);
    if (!written) return;
    event.clipboardData.setData("text/plain", written.text);
    event.clipboardData.setData("text/html", written.html);
    event.preventDefault();
    return;
  }
  const copied = document.createElement("div");
  for (let at = 0; at < selection.rangeCount; at++) copied.append(selection.getRangeAt(at).cloneContents());
  const stamps = copied.querySelectorAll("[data-message-stamp]");
  const chips = copied.querySelectorAll("[data-copy]");
  if (chips.length === 0 && stamps.length === 0) return;
  stamps.forEach((stamp) => stamp.remove());
  chips.forEach((chip) => chip.replaceWith(chip.getAttribute("data-copy") ?? ""));
  // Laid out, out of sight, so `innerText` keeps the paragraphs' line breaks.
  copied.style.cssText = "position:fixed;left:0;top:0;opacity:0;pointer-events:none;white-space:pre-wrap";
  document.body.append(copied);
  const text = copied.innerText;
  copied.remove();
  event.clipboardData.setData("text/plain", text);
  event.preventDefault();
}

/** The chip a span the rewriting step marked stands for, or null for an ordinary span. */
function chipFor(marks: Record<string, string | undefined>, children: ReactNode, mentions: Mentions | undefined): ReactNode | null {
  const referenced = marks['data-reference-mention'];
  const referencedId = marks['data-reference-id'];
  // A bare `@task` is a reference with an empty id.
  if (referenced && referencedId !== undefined) {
    if (mentions?.reference) return mentions.reference(referenced as AtelierKind, referencedId);
  }
  const attached = marks['data-attachment-mention'];
  if (attached !== undefined && mentions?.attachment) {
    return mentions.attachment(Number(attached));
  }
  const time = marks['data-time-mention'];
  if (time !== undefined && mentions?.time) return mentions.time(Number(time), textOf(children));
  const path = marks['data-path-mention'];
  if (path && mentions?.path) {
    const line = marks['data-path-line'];
    const written = textOf(children);
    return mentions.path(
      path,
      written || path,
      line ? Number(line) : null,
      lastLineOf(marks['data-path-range']),
      marks['data-path-in-code'] !== undefined,
    );
  }
  return null;
}

const PROSE_CLASSES =
  "prose prose-sm dark:prose-invert max-w-none " +
  // Tighten vertical rhythm: prose-sm defaults are tuned for long-form docs,
  // not the terse fields rendered here.
  "prose-p:my-2 prose-headings:mt-3 prose-headings:mb-2 " +
  "prose-ul:my-2 prose-ol:my-2 prose-li:my-0.5 " +
  "[&>*:first-child]:mt-0 [&>*:last-child]:mb-0 " +
  "prose-pre:bg-zinc-900 prose-pre:text-zinc-100 " +
  // The block keeps its own breathing room now that the stripped inner box
  // is no longer providing any (bw-dusu.1).
  "prose-pre:p-3 " +
  "prose-code:text-sm prose-code:bg-zinc-100 dark:prose-code:bg-zinc-800 " +
  "prose-code:px-1 prose-code:py-0.5 prose-code:rounded " +
  // The typography preset draws a backtick of its own before and after every
  // quoted word — the markdown that was already spent making the chip. So a
  // command in a message read `like this`, quote marks and all, while a fenced
  // block (which the preset exempts) read correctly (bw-3ndt.1).
  "prose-code:before:content-none prose-code:after:content-none " +
  // A fenced block is ONE box. Everything on the line above dresses a quoted
  // word inside a sentence -- a fill of its own, a little padding, rounded
  // corners -- and the preset hands it to every `code` element, the one inside
  // a fenced block included. So a block was drawn as its own dark box with a
  // second, lighter box painted inside it, and highlight.js's stylesheet
  // (`pre code.hljs { padding: 1em }`) pushed that inner box a further line
  // clear of the code. Code inside a block wears the block's own colours and
  // nothing else; an inline `word` is untouched (bw-dusu.1).
  "[&_pre_code]:bg-transparent [&_pre_code]:p-0 [&_pre_code]:text-inherit " +
  "[&_pre_code]:rounded-none [&_pre_code.hljs]:bg-transparent [&_pre_code.hljs]:p-0 " +
  // A pasted path or a long address must not push the column wider than its box.
  "prose-pre:overflow-x-auto break-words " +
  // A table is its own sideways scroller. Left alone, a table never narrows
  // past its min-content width, so on a phone every column collapses to its
  // longest word and the rows stack up into an unreadable comb -- the manager's
  // "tables arr too cramped cureently on mobile ... the columns should be
  // horizontally scrollable inside the table". Making the table a block gives
  // it a scroll box of its own; keeping cells on one line puts the columns at
  // the width they were written at and lets the user push them along
  // sideways. The scrolling stays INSIDE the table, so the message around it
  // and the page behind it do not move (bw-343e.2).
  "[&_table]:block [&_table]:max-w-full [&_table]:overflow-x-auto " +
  "[&_th]:whitespace-nowrap [&_td]:whitespace-nowrap " +
  // A badge that may wrap sets its own `white-space`, so the cell's rule does
  // not reach it. Able to break between any two letters, it has a min-content
  // width of about one letter, and its column shrinks to the header's width.
  "[&_th_[data-slot=badge]]:whitespace-nowrap [&_td_[data-slot=badge]]:whitespace-nowrap";

/**
 * The words inside a marked span — what the user actually wrote, which is
 * what a chip draws and what a copied command must still contain.
 */
function textOf(children: ReactNode): string {
  if (typeof children === 'string') return children;
  if (Array.isArray(children)) return children.map(textOf).join('');
  if (isValidElement<{ children?: ReactNode }>(children)) return textOf(children.props.children);
  return '';
}

/**
 * The exact text of a fenced block, read off the parsed markdown rather than
 * off what is drawn. By the time it is drawn, highlighting has cut the code
 * into coloured spans and a path written inside it may have become a chip, so
 * the drawn children no longer spell out what the writer typed (bw-o4rj.1).
 */
function writtenCode(node: unknown): string {
  const part = node as { type?: string; value?: string; children?: unknown[] } | null | undefined;
  if (!part) return '';
  if (part.type === 'text') return part.value ?? '';
  return (part.children ?? []).map(writtenCode).join('');
}

/**
 * A fenced block with the one thing a reader most often wants from it: a
 * button in its corner that takes the code away whole (bw-o4rj.1).
 *
 * The button sits in a box around the block and not inside it, because the
 * block is its own sideways scroller and anything inside would slide off with
 * the long line it was pinned beside. It is drawn faintly at rest rather than
 * on hover alone, so a reader on a touch screen -- who never hovers -- can
 * still see that the code can be taken.
 */
function CodeBlock({ code, children, className, ...props }: ComponentPropsWithoutRef<'pre'> & {
  code: string;
}) {
  const [copied, setCopied] = useState(false);
  const reset = useRef<ReturnType<typeof setTimeout>>();
  useEffect(() => () => clearTimeout(reset.current), []);
  const copy = (button: HTMLButtonElement) => {
    void copyText(code).then((done) => {
      if (!done) return void toast(COPY_REFUSED);
      setCopied(true);
      clearTimeout(reset.current);
      reset.current = setTimeout(() => setCopied(false), 2000);
      animateAction(button.previousElementSibling, 'copy-code', [
        { boxShadow: 'inset 0 0 0 2px hsl(var(--success) / .7)' },
        { boxShadow: 'inset 0 0 0 2px transparent' },
      ], 430);
      accent(button, 'code-check');
    });
  };
  return (
    // The prose preset takes the margin off its own first and last child, and
    // the block is no longer that child; the box it now sits in passes that
    // same reset down to it.
    <div className="group relative [&:first-child>pre]:mt-0 [&:last-child>pre]:mb-0">
      <pre className={className} {...props}>{children}</pre>
      <Button
        type="button"
        variant="ghost"
        size="2xs"
        mode="icon"
        aria-label={copied ? 'Code copied' : 'Copy code'}
        data-testid="markdown-copy-code"
        className={cn(
          // Small enough to sit inside a block of a single line with air above
          // and below it: the shortest block a reader ever meets is one line
          // tall, and a button the height of a control filled it edge to edge
          // and sat on its bottom border (bw-bl4g.1).
          'absolute right-1.5 top-1.5 border border-zinc-700 bg-zinc-800/90',
          'text-zinc-400 opacity-70 transition hover:bg-zinc-700 hover:text-zinc-50',
          'focus-visible:opacity-100 group-hover:opacity-100',
          copied && 'text-success opacity-100',
        )}
        onClick={event => copy(event.currentTarget)}
      >
        {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
      </Button>
    </div>
  );
}

/**
 * The last line of a marked range — `3-9` is line 9 — or nothing when the span
 * named a single line or none at all (`references.ts`).
 */
function lastLineOf(range: string | undefined): number | null {
  const last = range?.split('-')[1];
  const line = last ? Number(last) : NaN;
  return Number.isFinite(line) ? line : null;
}

/**
 * Whether the words of a link are the address itself.
 *
 * That is what a pasted address looks like once the markdown dialect has turned
 * it into a link: the words and the destination are the same string, give or
 * take the scheme the dialect fills in for `www.…`. Anything else is a phrase
 * somebody chose.
 */
function wroteItOut(href: string, written: string): boolean {
  const words = written.trim();
  if (!words) return true;
  return words === href || `http://${words}` === href || `https://${words}` === href;
}

interface LocalTarget {
  path: string;
  line: number | null;
}

/**
 * A markdown link that names a file on disk, drawn as the badge every other
 * file in this app is drawn as.
 *
 * It carries the same marks a `PathChip` carries and no handler of its own, so
 * the one set of handlers around the body answers it — the Files tab on a
 * click, the editor on Alt-click, the menu on a right-click (bw-g3o3.9).
 */
function FileLinkBadge({ href, target, children }: {
  href: string;
  target: LocalTarget;
  children: ReactNode;
}) {
  const kind = fileKind(target.path);
  const Icon = FILE_KINDS[kind].icon;
  return (
    <Tooltip label={`Open ${target.path}${target.line === null ? '' : ` at line ${target.line}`}`}>
      <Badge asChild variant="primary" appearance="outline" size="sm" shape="circle" wrap className={cn(FILE_BADGE_CLASS, FILE_KINDS[kind].color)}>
        <a
          href={href}
          data-path-mention={target.path}
          {...(target.line === null ? {} : { 'data-path-line': String(target.line) })}
          data-testid="markdown-file-link"
          data-file-kind={kind}
        >
          <Icon className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
          <span>{children}</span>
          {target.line === null ? null : <span className="text-muted-foreground">:{target.line}</span>}
        </a>
      </Badge>
    </Tooltip>
  );
}

type WebKind = 'commit' | 'pull' | 'issue' | 'site';

interface WebTarget {
  kind: WebKind;
  host: string;
  label: string;
  favicon: string;
}

const WEB_KINDS: Record<WebKind, { icon: LucideIcon; color: string; title: string }> = {
  commit: { icon: GitCommitHorizontal, color: 'border-[#e37933]/40 bg-[#e37933]/10 text-[#e37933] hover:bg-[#e37933]/15', title: 'Commit' },
  pull: { icon: GitPullRequest, color: 'border-[#a074c4]/40 bg-[#a074c4]/10 text-[#a074c4] hover:bg-[#a074c4]/15', title: 'Pull request' },
  issue: { icon: CircleDot, color: 'border-[#8dc149]/40 bg-[#8dc149]/10 text-[#8dc149] hover:bg-[#8dc149]/15', title: 'Issue' },
  site: { icon: Globe2, color: 'border-muted-foreground/30 bg-muted/30 text-foreground hover:bg-muted/50', title: 'Website' },
};

function webTarget(href: string): WebTarget | null {
  let url: URL;
  try { url = new URL(href); } catch { return null; }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
  if (['localhost', '127.0.0.1', '0.0.0.0', '[::1]'].includes(url.hostname)) return null;

  const parts = url.pathname.split('/').filter(Boolean);
  let kind: WebKind = 'site';
  let label = url.hostname.replace(/^www\./, '');
  if (url.hostname === 'github.com' && parts.length >= 4) {
    const [owner, repo, entity, value] = parts;
    if (entity === 'commit') {
      kind = 'commit';
      label = `${owner}/${repo}@${value.slice(0, 7)}`;
    } else if (entity === 'pull' && /^\d+$/.test(value)) {
      kind = 'pull';
      label = `${owner}/${repo} #${value}`;
    } else if (entity === 'issues' && /^\d+$/.test(value)) {
      kind = 'issue';
      label = `${owner}/${repo} #${value}`;
    }
  } else if (url.hostname === 'gitlab.com') {
    const marker = parts.indexOf('-');
    const entity = marker >= 0 ? parts[marker + 1] : '';
    const value = marker >= 0 ? parts[marker + 2] ?? '' : '';
    const repo = marker >= 2 ? `${parts[marker - 2]}/${parts[marker - 1]}` : '';
    if (entity === 'commit') {
      kind = 'commit';
      label = `${repo}@${value.slice(0, 7)}`;
    } else if (entity === 'merge_requests' && /^\d+$/.test(value)) {
      kind = 'pull';
      label = `${repo} !${value}`;
    } else if (entity === 'issues' && /^\d+$/.test(value)) {
      kind = 'issue';
      label = `${repo} #${value}`;
    }
  }
  return { kind, host: url.hostname, label, favicon: `${url.origin}/favicon.ico` };
}

function SiteIcon({ target }: { target: WebTarget }) {
  if (target.kind !== 'site') {
    const Icon = WEB_KINDS[target.kind].icon;
    return <Icon className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />;
  }
  // Keyed on the address so a badge redrawn for a different site starts from
  // the globe again rather than showing the last site's mark while the new one
  // is still on its way.
  return <SiteMark key={target.favicon} favicon={target.favicon} />;
}

/**
 * The globe stands in for a site's own mark until the mark itself arrives, and
 * is then REPLACED by it — one icon on the badge at a time, always in the
 * same place.
 *
 * The two used to be stacked: a globe and the mark both absolutely placed in a
 * box of their own, so a site that had a mark drew it over the globe rather
 * than in place of it — and drew it a whole line away. An absolutely placed box
 * is still moved by its own margins, and an image inside a message is written
 * by the typography preset with `2em` of margin above and below (`.prose
 * :where(img)`), which at this text size is about the height of a line: the
 * mark landed off the top-left corner of the pill BELOW its own, over a globe
 * belonging to another site (the manager's report, seven sources in one
 * answer). Swapping one icon for the other cannot overlap, and `my-0` puts the
 * preset's margin back to nothing now that the mark is a box in the line rather
 * than one floating over it.
 *
 * The mark is mounted from the first draw, hidden until it has loaded, because
 * an image that is not in the page fetches nothing: rendering the globe alone
 * and the mark only once loaded would be waiting for a load nobody asked for.
 * `display` is set inline rather than by class or the `hidden` attribute so
 * that no rule of the badge's own can outrank it and reveal a half-loaded mark.
 */
function SiteMark({ favicon }: { favicon: string }) {
  const [mark, setMark] = useState<'waiting' | 'drawn' | 'missing'>('waiting');
  return (
    <>
      {mark === 'drawn' ? null : <Globe2 className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />}
      {mark === 'missing' ? null : (
        // eslint-disable-next-line @next/next/no-img-element -- a favicon from another site, drawn as is
        <img
          src={favicon}
          alt=""
          aria-hidden="true"
          loading="eager"
          decoding="async"
          referrerPolicy="no-referrer"
          // The same box the globe occupies, down to the pixel the chip's own
          // rule pulls every icon left by (`[&_svg]:-ms-px` in badge.tsx),
          // which reaches svg icons only.
          className="my-0 mr-0.5 -ms-px h-3 w-3 shrink-0 rounded-[2px] object-contain"
          style={mark === 'drawn' ? undefined : { display: 'none' }}
          data-testid="external-favicon"
          onLoad={() => setMark('drawn')}
          onError={() => setMark('missing')}
        />
      )}
    </>
  );
}

function WebLinkBadge({ href, target, children }: { href: string; target: WebTarget; children: ReactNode }) {
  const written = textOf(children);
  const label = wroteItOut(href, written) ? target.label : children;
  const definition = WEB_KINDS[target.kind];
  return (
    <Tooltip label={`Open ${definition.title.toLowerCase()} on ${target.host}`}>
      <Badge asChild variant="primary" appearance="outline" size="sm" shape="circle" wrap className={cn('mx-0.5 break-normal align-middle no-underline [overflow-wrap:anywhere]', definition.color)}>
        <a href={href} target="_blank" rel="noopener noreferrer" data-testid="markdown-web-badge" data-web-kind={target.kind}>
          <SiteIcon target={target} />
          <span>{label}</span>
        </a>
      </Badge>
    </Tooltip>
  );
}

/**
 * Where a link's own name is on the machine, or null when nothing here can say.
 *
 * A markdown file writes its links the way a person writes them — `./notes.md`,
 * `../src/a.ts`, `docs/guide.md` — and every one of those means "next to me".
 * So a relative name is resolved against the folder the words were read out of,
 * and without that folder it is not an address at all and stays a plain link
 * (bw-ewem.1).
 */
function machinePath(name: string, base?: string): string | null {
  if (name.startsWith('/') || /^[A-Za-z]:[\\/]/.test(name)) return name;
  // A scheme means an address on the web, not a name in somebody's folder.
  if (/^[a-z][a-z0-9+.-]*:/i.test(name)) return null;
  if (!base) return null;
  // No home to hang a `~` on: a markdown file's folder answers `./` and `../`
  // and nothing else. `resolvePath` flattens the result, so `../..` really does
  // walk up before the jail below is asked about where it landed.
  return resolvePath(name, { cwd: base, home: '' });
}

/**
 * A path the host can open, rather than an address the browser should visit.
 *
 * `base` is the folder the words themselves came from, when there is one.
 */
function localTarget(href: string, base?: string): LocalTarget | null {
  // `#installing` alone names a place in THESE words. There is no file in it.
  if (href.startsWith('#')) return null;

  let written: string;
  if (href.startsWith('file://')) {
    try { written = decodeURIComponent(new URL(href).pathname); } catch { return null; }
  } else {
    try { written = decodeURIComponent(href); } catch { return null; }
  }

  // What a link ends in is not part of the name of the file: an agent's
  // citation ends `:42` or `:42:7` — editors only need the line — and a
  // markdown link ends `#L12-L40` or `#installing`. The lines are read by the
  // one grammar that reads them everywhere (`references.ts`); whatever anchor
  // is left is a place inside the file and not a file of its own.
  const { path: named, line } = peelLines(written, { bareHash: false });
  const anchor = named.indexOf('#');
  const name = anchor < 0 ? named : named.slice(0, anchor);
  if (!name) return null;

  const path = machinePath(name, base);
  // A leading slash is also an in-app URL. Limit Unix paths to the locations
  // people can actually link to under the backend's filesystem policy — which
  // is the same rule that stops `../../../../etc/passwd` becoming something
  // this app offers to open, since resolving it lands outside home. The temp
  // folder is the one place outside home it may read.
  if (path === null) return null;
  if (!/^\/(home|Users|tmp)\//.test(path) && !/^[A-Za-z]:[\\/]/.test(path)) return null;
  return { path, line };
}

/**
 * A browser cannot read an agent's absolute filesystem path directly. Send
 * local images through the backend's origin-checked, path-checked media
 * route; the route returns 403/404 for anything the app is not allowed to
 * expose, leaving the image's alt text as the safe failure state.
 */
function localImageSource(src: string, base?: string): string | null {
  const target = localTarget(src, base);
  if (!target || target.line !== null) return null;
  return `/api/fs/media?path=${encodeURIComponent(target.path)}`;
}

/** `localImageSource` for each address in a `srcset`, keeping its descriptor. */
function localSourceSet(srcSet: string, base?: string): string {
  return srcSet
    .split(/,\s+/)
    .map((candidate) => {
      const [address, ...descriptor] = candidate.trim().split(/\s+/);
      return [localImageSource(address, base) ?? address, ...descriptor].join(' ');
    })
    .join(', ');
}

/**
 * GitHub's own additions, because that is the dialect agents and card fields
 * are written in: tables, task lists, strikethrough, and a bare address
 * becoming a link without anyone having to bracket it.
 */
type PluggableList = NonNullable<Options["rehypePlugins"]>;

const REMARK_PLUGINS: PluggableList = [remarkGfm, remarkBreaks];

/** Parses a document's own HTML and removes whatever is not safe to draw. */
const HTML_PLUGINS: PluggableList = [rehypePlaceholders, rehypeRaw, [rehypeSanitize, DOCUMENT_SCHEMA]];

/**
 * Images in a document sit in the line, so a row of badges is a row and
 * `align="center"` centres a logo.
 */
const DOCUMENT_CLASSES = "[&_img]:my-0 [&_img]:inline-block [&_summary]:cursor-pointer";

/**
 * Code highlighting, set up once for the page.
 *
 * `rehype-highlight` builds a highlighter and registers every language it
 * bundles each time the plugin is set up, and react-markdown sets its plugins
 * up again on every render. An answer being written renders its last block
 * once per word, so every word registered some forty languages before a single
 * one was used (bw-j29w). The transform it returns keeps nothing between
 * documents, so one serves every block.
 */
let highlighting: ReturnType<typeof rehypeHighlight> | null = null;
function rehypeHighlightOnce() {
  highlighting ??= rehypeHighlight();
  return highlighting;
}

/** Anything that reaches across a blank line to text outside its own block. */
const SPANS_BLANK_LINES = /^ {0,3}\[[^\]]+\]:|<!--|<(pre|script|style|textarea)[\s>]/im;
const FENCE = /^ {0,3}(`{3,}|~{3,})/;
/** A line that may continue the block above it even after a blank line. */
const CARRIES_ON = /^(\s|[-*+](\s|$)|\d{1,9}[.)](\s|$)|>)/;

/**
 * The words cut into top-level blocks that parse the same apart as together.
 *
 * An answer streams in at the end, and parsing it whole re-reads every
 * paragraph already written, once a frame. Cut into blocks, only the last one
 * is still changing; the rest are drawn once and kept. A cut is made only
 * before a line that starts a new block by itself: after a blank line, outside
 * a fence, and not an item, an indented line or a quote that could belong to
 * the block above. Text containing anything that reaches across blank lines — a
 * reference definition, a comment, raw preformatted HTML — stay whole.
 */
export function markdownBlocks(text: string): string[] {
  if (SPANS_BLANK_LINES.test(text)) return [text];
  const lines = text.split("\n");
  const blocks: string[] = [];
  let from = 0;
  let fence: string | null = null;
  let blankBefore = false;
  let at = 0;
  lines.forEach((line, index) => {
    if (fence === null && blankBefore && index > 0 && line.trim() !== "" && !CARRIES_ON.test(line)) {
      blocks.push(text.slice(from, at));
      from = at;
    }
    fence = fenceAfter(line, fence);
    blankBefore = line.trim() === "";
    at += line.length + 1;
  });
  blocks.push(text.slice(from));
  return blocks;
}

/** The fence open after this line, given the one open before it. */
function fenceAfter(line: string, fence: string | null): string | null {
  const opens = FENCE.exec(line)?.[1];
  if (fence === null) return opens ?? null;
  return opens && opens[0] === fence[0] && opens.length >= fence.length && line.trim() === opens ? null : fence;
}

/** Whether the words end inside a code fence that has not been closed yet. */
function endsInOpenFence(text: string): boolean {
  let fence: string | null = null;
  for (const line of text.split("\n")) fence = fenceAfter(line, fence);
  return fence !== null;
}

/** One block of the words, parsed again only when its own text changes. */
const MarkdownBlock = memo(function MarkdownBlock({
  text,
  components,
  rehypePlugins,
}: {
  text: string;
  components: Components;
  rehypePlugins: PluggableList;
}) {
  return (
    <ReactMarkdown remarkPlugins={REMARK_PLUGINS} rehypePlugins={rehypePlugins} components={components}>
      {text}
    </ReactMarkdown>
  );
});

export function MarkdownBody({
  children,
  className,
  mentions,
  base,
  html = false,
}: {
  children: string;
  className?: string;
  mentions?: Mentions;
  /**
   * Whether the words are a document that may carry HTML, such as a README,
   * drawn the way GitHub draws it: sanitized elements. Off, as in a chat, a
   * tag is text somebody typed and stays visible as written.
   */
  html?: boolean;
  /**
   * The folder these words were read out of, which is what a link inside them
   * is written against. The Files tab knows it and passes it; a chat message
   * came from nobody's folder and passes nothing, so there only an address
   * written out in full opens, exactly as before (bw-ewem.1).
   */
  base?: string;
}) {
  // Every file named in the words opens the same way, whether the words are a
  // chat message or a card's own field: one set of handlers on the body, and
  // not a handler on each badge inside it (bw-g3o3.9).
  const paths = usePathActions();
  // Made once per set of mentions, not on every draw. A new `components` object
  // is a new component TYPE for every link, code block and marked name, and
  // React throws away and rebuilds each of those elements whenever a type
  // changes — once a frame for an answer that is still streaming in.
  const components = useMemo<Components>(() => ({
    // Every fenced block is a box with a copy button in its corner; an
    // inline `word` is not a block and is untouched (bw-o4rj.1).
    pre: ({ node, ...props }) => (
      <CodeBlock code={writtenCode(node)} {...props} />
    ),
    img: ({ node: _node, ...props }) => {
      const src = String(props.src ?? '');
      const local = localImageSource(src, base);
      return (
        // eslint-disable-next-line @next/next/no-img-element, jsx-a11y/alt-text -- the alt text comes from the markdown through props
        <img
          {...props}
          src={local ?? src}
          // The stylesheet's `height: auto` outranks a height written on the
          // image, so one given without a width is set here.
          style={html && props.height && !props.width ? { height: Number(props.height) || undefined } : undefined}
          className={cn('max-h-[70vh] max-w-full object-contain', !html && 'rounded-lg', props.className)}
          data-testid={local ? 'markdown-local-image' : 'markdown-image'}
        />
      );
    },
    source: ({ node: _node, ...props }) => (
      <source {...props} srcSet={props.srcSet && localSourceSet(props.srcSet, base)} />
    ),
    // A link leaves for its own tab and cannot reach back into this one.
    a: ({ node, ...props }) => {
      const href = String(props.href ?? '');
      const local = localTarget(href, base);
      // A linked image in a document is drawn as the image, not inside a badge.
      if (html && hasImage(node)) {
        return <a {...props} target="_blank" rel="noopener noreferrer" data-path-mention={local?.path} data-testid="markdown-image-link" />;
      }
      if (local) return (
        <FileLinkBadge href={href} target={local}>
          {props.children}
        </FileLinkBadge>
      );
      const web = webTarget(href);
      if (web) return <WebLinkBadge href={href} target={web}>{props.children}</WebLinkBadge>;
      return <a {...props} target="_blank" rel="noopener noreferrer" data-testid="markdown-link" />;
    },
    // A name the rewriting step marked. Everything else drawn as a span
    // stays a span, so nothing about ordinary text changes.
    span: ({ node: _node, ...props }) => {
      const marks = props as Record<string, string | undefined>;
      const gitName = marks['data-git-mention'];
      if (gitName && mentions?.git) return mentions.git(gitName, props.children);
      const chip = chipFor(marks, props.children, mentions);
      // What it stands for rides on a box that draws nothing (`copyWritten`).
      return chip === null ? <span {...props} /> : <span data-copy={marks['data-copy']} className="contents">{chip}</span>;
    },
  }), [base, html, mentions]);
  const rehypePlugins = useMemo<PluggableList>(
    () => [
      ...(html ? HTML_PLUGINS : []),
      rehypeHighlightOnce,
      ...(mentions ? [[rehypeMentions, mentions.split, Boolean(mentions.git)] as PluggableList[number]] : []),
    ],
    [html, mentions],
  );
  // A code block still being written is coloured once it closes, not again on
  // every frame it grows.
  const plainPlugins = useMemo<PluggableList>(() => rehypePlugins.filter((plugin) => plugin !== rehypeHighlightOnce), [rehypePlugins]);
  // An HTML element may hold several blocks, so a document is parsed whole.
  const blocks = useMemo(() => (html ? [children] : markdownBlocks(children)), [children, html]);
  const lastIsOpen = endsInOpenFence(blocks[blocks.length - 1] ?? "");
  return (
    <>
    <div className={cn(PROSE_CLASSES, html && DOCUMENT_CLASSES, className)} {...paths.chips} onCopy={copyWritten}>
      {blocks.map((block, index) => (
        <MarkdownBlock
          key={index}
          text={block}
          components={components}
          rehypePlugins={lastIsOpen && index === blocks.length - 1 ? plainPlugins : rehypePlugins}
        />
      ))}
    </div>
    {/* Outside the prose, which styles its own first and last child. */}
    {paths.menu}
    </>
  );
}
