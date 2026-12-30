import type { CSSProperties, ReactNode } from 'react';

import {
  Archive,
  ArrowDown,
  ArrowUp,
  Bot,
  Check,
  CheckCircle2,
  ChevronRight,
  Circle,
  Clock3,
  Copy,
  FileCode2,
  Folder,
  FolderOpen,
  GitBranch,
  ListFilter,
  MessageSquare,
  MoreHorizontal,
  PanelLeft,
  Paperclip,
  Pencil,
  Pin,
  Plus,
  Quote,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Square,
  Terminal,
  Trash2,
  X,
} from 'lucide-react';
import { Easing, interpolate, useCurrentFrame, useVideoConfig } from 'remotion';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';

import { Work } from './work';

export const sections = [
  {
    name: 'Message input',
    items: [
      'Edit queued message',
      'Send now',
      'Delete from queue',
      'Paste screenshot',
      'Remove attachment',
      'Insert a file reference',
      'Recall last message',
    ],
  },
  {
    name: 'Conversation',
    items: [
      'Copy response',
      'Copy code',
      'Quote selection',
      'Choose an answer',
      'Add a note',
      'Expand tool output',
      'Stop the agent',
    ],
  },
  {
    name: 'Chat list',
    items: [
      'Switch chats',
      'Pin chat',
      'Archive chat',
      'Undo archive',
      'Rename chat',
      'Jump to latest',
      'Filter unread chats',
    ],
  },
  {
    name: 'Workspace',
    items: [
      'Open a file',
      'Reorder tabs',
      'Reveal in tree',
      'Expand a folder',
      'Save a file',
      'Open terminal',
      'Next search result',
    ],
  },
  {
    name: 'Agents & tasks',
    items: [
      'Finish subagent',
      'Advance workflow',
      'Merge branch',
      'Create task',
      'Start task',
      'Pass a check',
      'Reopen task',
    ],
  },
  {
    name: 'Review',
    items: [
      'Stage file',
      'Switch diff layout',
      'Copy file path',
      'Zoom comparison',
      'Drag comparison divider',
      'Reset zoom',
      'Commit changes',
    ],
  },
];

type Shot = { index: number; t: number; w: number };
const progress = (t: number, ms = 380, delay = 0) =>
  interpolate(t, [delay, delay + ms], [0, 1], {
    extrapolateLeft: 'clamp',
    extrapolateRight: 'clamp',
    easing: Easing.bezier(0.2, 0.75, 0.2, 1),
  });
const pop = (t: number) => progress(t, 230) * 1.14 - 0.14 * progress(t, 200, 175);
const flash = (t: number) => progress(t, 160) * (1 - progress(t, 470, 170));
const offset = (x: number, y: number, s = 1): CSSProperties => ({ transform: `translate(${x}px,${y}px) scale(${s})` });
const enter = (t: number, x = 0, y = 18): CSSProperties => {
  const p = progress(t);
  return { ...offset((1 - p) * x, (1 - p) * y, 0.94 + 0.06 * pop(t)), opacity: p };
};

const text = 'Check the mobile layout.';
function Draft({ children, stop = false }: { children: ReactNode; stop?: boolean }) {
  return (
    <Panel style={{ background: '#111114', borderColor: '#595961' }}>
      <div style={{ minHeight: 26 }}>{children}</div>
      <div className="tools">
        <Paperclip />
        <SlidersHorizontal />
        <Button asChild size="icon" radius="full" variant={stop ? 'destructive' : 'primary'} className="right">
          <span>{stop ? <Square fill="currentColor" /> : <ArrowUp />}</span>
        </Button>
      </div>
    </Panel>
  );
}
const placeholder = <span className="dim">Message the agent…</span>;

function Thumbnail({ alt = false }: { alt?: boolean }) {
  return (
    <svg className="tile" aria-hidden viewBox="0 0 80 80">
      <rect width="80" height="80" fill={alt ? '#f8bc91' : '#85bdec'} />
      <circle cx={alt ? 47 : 29} cy="24" r="12" fill="#fff2c9" />
      <path d="M0 50L16 30L36 43L58 26L80 42V80H0Z" fill={alt ? '#bd7873' : '#4874a8'} />
      <path d="M0 62L28 43L60 58L80 49V80H0Z" fill={alt ? '#744c61' : '#284569'} />
      <path d="M0 66Q40 57 80 64V80H0Z" fill={alt ? '#392533' : '#142a3e'} />
    </svg>
  );
}

function Composer({ index: i, t, w }: Shot) {
  const p = progress(t),
    a = pop(t),
    b = flash(t),
    active = t >= 0;
  if (i < 3) {
    const editing = i === 0,
      send = i === 1;
    return (
      <div style={{ position: 'relative' }}>
        <Panel
          style={{
            borderStyle: 'dashed',
            opacity: 1 - p,
            transform: i === 2 ? `translateX(${-p * w * 0.44}px) rotate(${-4 * p}deg)` : 'none',
          }}
        >
          <div className="line small dim">
            <Clock3 />
            Up next
            <div className="right line">
              {[ArrowUp, Pencil, X].map((Icon, k) => (
                <span
                  key={k}
                  style={{
                    ...offset(0, 0, k === [1, 0, 2][i] ? 1 + 0.25 * b : 1),
                    color: k === [1, 0, 2][i] ? '#a9d4ff' : '',
                  }}
                >
                  <Icon />
                </span>
              ))}
            </div>
          </div>
          <div style={{ marginTop: 6, opacity: i === 2 ? 1 : 0 }}>{text}</div>
        </Panel>
        {i !== 2 && (
          <div style={{ position: 'absolute', top: 42, left: 16, zIndex: 2, ...offset(0, editing ? 70 * p : -24 * p) }}>
            {text}
            {editing && p > 0.9 && <span className="blue">│</span>}
          </div>
        )}
        {send && (
          <div
            style={{
              position: 'absolute',
              top: 0,
              left: 0,
              right: 0,
              opacity: p,
              height: 62,
              borderRadius: 10,
              background: '#303036',
              borderLeft: '3px solid #ccc',
              ...offset(0, 15 * (1 - p)),
            }}
          />
        )}
        {i === 2 && (
          <div
            className="line dim"
            style={{ position: 'absolute', right: 10, top: 25, opacity: b, ...offset(0, 0, 0.9 + 0.2 * b) }}
          >
            <Trash2 />
            Removed
          </div>
        )}
        <div style={{ marginTop: 12 }}>
          <Draft stop>{!editing || !active ? placeholder : null}</Draft>
        </div>
      </div>
    );
  }
  if (i === 3 || i === 4) {
    const adding = i === 3;
    return (
      <Panel>
        <div className="line" style={{ marginBottom: 14 }}>
          <div
            style={{
              ...offset(0, adding ? 25 * (1 - p) : -20 * p, adding ? 0.3 + 0.7 * a : 1 - p * 0.55),
              opacity: adding ? p : 1 - p,
            }}
          >
            <Thumbnail />
            <span className="box" style={{ position: 'absolute', padding: 2, right: -5, top: -5, borderRadius: 20 }}>
              <X />
            </span>
          </div>
          {!adding && (
            <div style={offset(-90 * progress(t, 330, 110), 0)}>
              <Thumbnail alt />
            </div>
          )}
        </div>
        <div className="line">
          Use this image.
          {(adding ? active : true) && (
            <span style={adding ? enter(t - 85, 20, 0) : {}} className="chip">
              cover.png
            </span>
          )}
        </div>
        <div className="tools">
          <Paperclip />
          <SlidersHorizontal />
          <ArrowUp className="right" />
        </div>
      </Panel>
    );
  }
  if (i === 5)
    return (
      <>
        <Panel style={{ opacity: 1 - p, ...offset(0, p * 50, 1 - 0.14 * p) }}>
          <div className="row focusline">
            <FileCode2 />
            layout.tsx
          </div>
          <div className="row dim">
            <FileCode2 />
            layout.test.tsx
          </div>
        </Panel>
        <Draft>
          Review{' '}
          {active ? (
            <span
              className="chip"
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 4,
                ...offset(-22 * (1 - p), -88 * (1 - p), 0.93 + 0.07 * a),
              }}
            >
              <FileCode2 />
              layout.tsx
            </span>
          ) : (
            '@lay'
          )}
        </Draft>
      </>
    );
  return (
    <>
      <div style={{ height: 60, position: 'relative' }}>
        <div className="box" style={{ position: 'absolute', right: 0, opacity: 1 - p }}>
          <span style={{ visibility: 'hidden' }}>{text}</span>
        </div>
        <div style={{ position: 'absolute', left: 15, right: 15, top: 15, zIndex: 3 }}>
          <div
            style={{
              position: 'absolute',
              left: 100 * (1 - p) + '%',
              whiteSpace: 'nowrap',
              transform: 'translate(' + -100 * (1 - p) + '%,' + 73 * p + 'px)',
            }}
          >
            {text}
          </div>
        </div>
      </div>
      <Draft>
        {!active && (
          <span className="line dim">
            <RotateCcw />
            Recall last message <kbd className="right key">Esc</kbd>
          </span>
        )}
      </Draft>
    </>
  );
}

function CopyMark({ t }: { t: number }) {
  const p = progress(t, 180),
    q = pop(t);
  return (
    <div style={{ position: 'relative', width: 28, height: 28, display: 'grid', placeItems: 'center' }}>
      <Copy style={{ opacity: 1 - p, transform: `scale(${1 - 0.6 * p}) rotate(${p * 25}deg)` }} />
      <Check className="green" style={{ position: 'absolute', opacity: p, ...offset(0, 0, q * 1.22) }} />
    </div>
  );
}

function Reply({ index: i, t, w }: Shot) {
  const p = progress(t),
    a = pop(t),
    b = flash(t),
    active = t >= 0;
  if (i === 7)
    return (
      <Panel>
        <div className="line small dim">
          <Bot />
          Agent
        </div>
        <p style={{ margin: '16px 0' }}>The mobile layout now fits the screen. All six checks passed.</p>
        <div className="line dim">
          <CopyMark t={t} />
          <span className="green small" style={{ opacity: p, ...offset(-12 * (1 - p), 0) }}>
            Copied
          </span>
          <MoreHorizontal className="right" />
        </div>
      </Panel>
    );
  if (i === 8)
    return (
      <Panel style={{ padding: 0, overflow: 'hidden' }}>
        <div className="line small dim" style={{ padding: '8px 16px' }}>
          TypeScript
          <div className="line right" style={{ color: active ? '#7ee6a1' : 'inherit' }}>
            <CopyMark t={t} />
            {active ? 'Copied' : 'Copy'}
          </div>
        </div>
        <div
          className="mono"
          style={{ background: '#111114', padding: 19, fontSize: w < 425 ? 14 : 17, position: 'relative' }}
        >
          <div
            style={{
              position: 'absolute',
              inset: 0,
              background: '#57e3a3',
              opacity: 0.17 * b,
              transformOrigin: 'left',
              transform: `scaleX(${p})`,
            }}
          />
          <span style={{ color: '#c79af2' }}>const</span> <span className="blue">limit</span> = 12;
          <br />
          <span style={{ color: '#c79af2' }}>return</span> items.slice(0, limit);
        </div>
      </Panel>
    );
  if (i === 9)
    return (
      <>
        <Panel>
          <div className="line">
            <span style={{ background: active ? 'transparent' : '#24558d' }}>All six checks passed.</span>
            <Quote className="right" />
          </div>
        </Panel>
        <Draft>
          <div
            className="line"
            style={{
              ...offset(0, -75 * (1 - p), 1 - 0.04 * (1 - p)),
              opacity: active ? 1 : 0,
              borderLeft: '3px solid #a3c9fa',
              paddingLeft: 10,
            }}
          >
            All six checks passed.
          </div>
          <div style={{ marginTop: 9 }}>Which screens did you test?</div>
        </Draft>
      </>
    );
  if (i === 10 || i === 11)
    return (
      <Panel style={{ borderColor: '#725326', background: '#231e16' }}>
        <div style={{ fontWeight: 600, marginBottom: 8 }}>Which format should I use?</div>
        {['PNG', 'SVG'].map((name, j) => {
          const selected = j === 0 && (active || i === 11);
          return (
            <div
              className="row"
              key={name}
              style={{
                height: 42,
                marginBottom: 5,
                border: '1px solid ' + (selected ? '#74abf3' : '#433b32'),
                background: selected ? '#1b2a3a' : '#191815',
              }}
            >
              <span
                style={{
                  width: 18,
                  height: 18,
                  borderRadius: '50%',
                  border: '1px solid #969899',
                  display: 'grid',
                  placeItems: 'center',
                }}
              >
                <span
                  style={{
                    background: '#87bdff',
                    width: 10,
                    height: 10,
                    borderRadius: '50%',
                    ...offset(0, 0, selected ? (i === 10 ? a : 1) : 0),
                    boxShadow: i === 10 && selected ? `0 0 0 ${b * 12}px #7aa6fc33` : 'none',
                  }}
                />
              </span>
              {name}
            </div>
          );
        })}
        <div className="line" style={{ marginTop: 10 }}>
          {i === 11 && active ? (
            <div
              className="box small"
              style={{ flex: 1, padding: 9, transformOrigin: 'left', transform: `scaleX(${a})` }}
            >
              <span className="dim">Add a note…</span>
            </div>
          ) : (
            <span className="small dim">Add note</span>
          )}
          <Button asChild size="sm" className="right" style={{ opacity: active || i === 11 ? 1 : 0.5 }}>
            <span>Answer</span>
          </Button>
        </div>
      </Panel>
    );
  if (i === 12)
    return (
      <Panel style={{ padding: 0 }}>
        <div className="row">
          <ChevronRight style={{ transform: `rotate(${90 * p}deg)` }} />
          <Terminal />
          <span className="mono">npm test</span>
          <CheckCircle2 className="green right" />
        </div>
        <div style={{ height: 124 * p, overflow: 'hidden' }}>
          <div
            className="mono"
            style={{
              background: '#111114',
              padding: 18,
              lineHeight: 1.65,
              fontSize: w < 422 ? 14 : 17,
              ...offset(0, -20 * (1 - p)),
            }}
          >
            <span className="green">✓</span> chat-motion.test.tsx
            <br />
            <span className="green">✓</span> attachment-grid.test.tsx
            <br />
            Tests <span className="green">12 passed</span>
          </div>
        </div>
      </Panel>
    );
  return (
    <>
      <div className="line dim">
        <Bot />
        {p > 0.55 ? 'Stopped' : 'Working…'}
      </div>
      <Panel>
        <div>Check it on mobile too.</div>
        <div className="tools">
          <Paperclip />
          <div className="right" style={{ position: 'relative', width: 40, height: 40 }}>
            <div
              style={{
                position: 'absolute',
                inset: 0,
                background: '#ad3a3c',
                borderRadius: 30,
                opacity: 1 - p,
                ...offset(0, 0, 1 - 0.55 * p),
                display: 'grid',
                placeItems: 'center',
              }}
            >
              <Square fill="white" stroke="white" />
            </div>
            <div
              style={{
                position: 'absolute',
                inset: 0,
                background: 'white',
                color: '#111',
                borderRadius: 30,
                display: 'grid',
                placeItems: 'center',
                opacity: p,
                transform: `scale(${a}) rotate(${(1 - p) * 90}deg)`,
              }}
            >
              <ArrowUp />
            </div>
          </div>
        </div>
      </Panel>
    </>
  );
}

function ChatList({ index: i, t }: Shot) {
  const p = progress(t),
    a = pop(t),
    b = flash(t),
    active = t >= 0;
  if (i === 19)
    return (
      <Panel style={{ position: 'relative', height: 233, overflow: 'hidden' }}>
        <div style={offset(0, -139 * progress(t, 480))}>
          {[
            'Check the layout on mobile.',
            'I found a clipped button.',
            'Can you fix it?',
            'The button fits now.',
            'Run the tests too.',
            'All 18 tests passed.',
          ].map((title, n) => (
            <div className="line" key={n} style={{ height: 58, justifyContent: n % 2 ? 'flex-start' : 'flex-end' }}>
              {n % 2 ? <Bot className="dim" /> : null}
              <div
                className="clip"
                style={n % 2 ? {} : { padding: '8px 12px', background: '#36363d', borderRadius: 12 }}
              >
                {title}
              </div>
            </div>
          ))}
        </div>
        <div
          className="line"
          style={{
            position: 'absolute',
            bottom: 14,
            left: '50%',
            background: '#e3efff',
            color: '#161a25',
            padding: '9px 16px',
            borderRadius: 30,
            transform: 'translateX(-50%) scale(' + (1 - 0.24 * p) + ')',
            opacity: 1 - p,
            whiteSpace: 'nowrap',
          }}
        >
          <ArrowDown />
          Latest
        </div>
      </Panel>
    );
  const pin = i === 15,
    archive = i === 16 || i === 17,
    rename = i === 18,
    filter = i === 20;
  const depart = i === 16 ? p : i === 17 ? 1 - p : 0;
  const names = ['Check mobile layout', 'Polish the search bar', 'Update the icons', 'Run unit tests'];
  return (
    <Panel>
      <div className="line small dim" style={{ margin: '0 10px 10px' }}>
        <MessageSquare />
        Chats
        {filter ? (
          <span style={{ color: active ? '#91c5ff' : '', ...offset(0, 0, 1 + 0.1 * b) }} className="right line">
            <ListFilter />
            {active ? 'Unread · 2' : 'All · 4'}
          </span>
        ) : archive ? (
          <div className="right line" style={{ color: depart > 0.7 ? '#93bdfb' : '', ...offset(0, 0, 1 + 0.15 * b) }}>
            <Archive />
            Archive
          </div>
        ) : (
          <Plus className="right" />
        )}
      </div>
      <div style={{ position: 'relative', height: 192 }}>
        {i === 14 && (
          <div
            style={{
              position: 'absolute',
              top: 0,
              left: 0,
              right: 0,
              height: 48,
              background: '#313743',
              borderRadius: 8,
              borderLeft: '3px solid #8cbdff',
              ...offset(0, 96 * p),
            }}
          />
        )}
        {names.map((title, n) => {
          const pinned = pin && n === 2,
            removed = archive && n === 1,
            editing = rename && n === 1,
            read = n % 2 === 0;
          const dy = pin
            ? (pinned ? -96 : n < 2 ? 48 : 0) * p
            : archive
              ? (removed ? -70 : n > 1 ? -48 : 0) * depart
              : filter
                ? -48 * Math.ceil(n / 2) * p
                : 0;
          return (
            <div
              className="row"
              key={n}
              style={{
                position: 'relative',
                zIndex: pinned || removed ? 2 : 1,
                opacity: removed ? 1 - depart : filter && read ? 1 - p : 1,
                transform:
                  'translate(' +
                  (removed ? depart * 36 : 0) +
                  '%,' +
                  dy +
                  'px) scale(' +
                  (removed ? 1 - 0.68 * depart : pinned ? 1 + 0.04 * b : 1) +
                  ')',
                background: editing ? '#30303a' : pinned ? '#273448' : '',
                color: i === 14 && n !== (active ? 2 : 0) ? '#a1a1aa' : '',
              }}
            >
              {pinned ? (
                <Pin className="blue" style={{ transform: 'rotate(' + (1 - a) * 65 + 'deg)' }} />
              ) : filter && !read ? (
                <Circle fill="currentColor" className="blue" style={{ width: 12 }} />
              ) : (
                <MessageSquare className="dim" />
              )}
              <span
                className="clip"
                style={
                  editing ? { borderBottom: '2px solid rgba(151,201,255,' + (1 - p) + ')', ...offset(0, -3 * b) } : {}
                }
              >
                {editing ? 'Fix the search bar' + (active ? '' : '│') : title}
              </span>
              {editing ? (
                <span className="right">
                  {active ? <Check style={enter(t, 0, 9)} className="green" /> : <Pencil />}
                </span>
              ) : (
                <span className="right dim small">{n * 3 + 1}m</span>
              )}
            </div>
          );
        })}
        {archive && (
          <div
            className="line"
            style={{
              position: 'absolute',
              bottom: 0,
              left: 10,
              right: 10,
              height: 41,
              opacity: depart,
              ...offset(0, 10 * (1 - depart)),
            }}
          >
            Chat archived
            <span className="line blue right">
              <RotateCcw />
              Undo
            </span>
          </div>
        )}
      </div>
    </Panel>
  );
}

function Workspace({ index: i, t, w }: Shot) {
  const p = progress(t),
    a = pop(t),
    b = flash(t),
    active = t >= 0;
  if (i === 23 || i === 24)
    return (
      <Panel>
        <div className="line dim small" style={{ margin: '0 10px 8px' }}>
          <PanelLeft />
          Files
        </div>
        <div className="row">
          <ChevronRight style={{ transform: 'rotate(' + 90 * p + 'deg)' }} />
          {active ? <FolderOpen /> : <Folder />}src
        </div>
        {['layout.tsx', 'search.tsx'].map((title, n) => (
          <div
            className="row"
            key={title}
            style={{
              marginLeft: 30,
              ...enter(t - 55 - n * 50, -19, -12),
              background: i === 23 && n === 1 ? '#243850' : '',
            }}
          >
            <FileCode2 className="blue" />
            {title}
            {i === 23 && n === 1 && (
              <span className="small right blue" style={enter(t - 180, 28, 0)}>
                Current file
              </span>
            )}
          </div>
        ))}
        <div className="row" style={offset(0, -96 * (1 - p))}>
          <ChevronRight />
          <Folder />
          tests
        </div>
      </Panel>
    );
  if (i === 27)
    return (
      <Panel>
        <div className="row rule" style={{ marginBottom: 8 }}>
          <Search />
          header<span className="right dim small">{active ? 2 : 1} of 2</span>
          <ArrowUp className="dim" />
          <ArrowDown className="blue" style={offset(0, 5 * b)} />
        </div>
        <div className="mono" style={{ position: 'relative', fontSize: w < 410 ? 15 : 17 }}>
          <div
            style={{
              position: 'absolute',
              left: 44,
              top: 6,
              width: '6.4ch',
              height: 29,
              background: '#85561c',
              borderRadius: 4,
              ...offset(0, p * 84),
            }}
          />
          {['header {', '  gap: 8px;', 'header nav {', '  display: flex;'].map((line, n) => (
            <div key={n} className="line" style={{ position: 'relative', height: 42, whiteSpace: 'pre' }}>
              <span className="dim" style={{ width: 36 }}>
                {12 + n}
              </span>
              {line}
            </div>
          ))}
        </div>
      </Panel>
    );
  const open = i === 21,
    reorder = i === 22,
    save = i === 25,
    terminal = i === 26;
  const tab = Math.min(169, (w - 50) / 2);
  return (
    <Panel style={{ padding: 0, overflow: 'hidden', position: 'relative', height: 224 }}>
      <div className="line rule" style={{ gap: 0 }}>
        {['layout.tsx', 'nav.tsx'].map((title, n) => {
          const current = open ? Number(active) === n : n === 0;
          return (
            <div
              className="row small"
              key={n}
              style={{
                width: tab,
                position: 'relative',
                gap: 6,
                borderRadius: 0,
                background: current ? '#31313b' : '#141417',
                borderTop: current ? '2px solid #8ebcff' : '2px solid transparent',
                zIndex: current ? 2 : 1,
                ...(open && n === 1
                  ? enter(t, -40, 0)
                  : reorder
                    ? offset((n ? -1 : 1) * tab * p, n ? 0 : -3 * b, 1 - 0.05 * b)
                    : {}),
              }}
            >
              <FileCode2 className="blue" />
              {title}
              {save && n === 0 ? (
                <div className="right">
                  {active ? (
                    <Check className="green" style={offset(0, 0, a)} />
                  ) : (
                    <Circle fill="currentColor" style={{ width: 10 }} />
                  )}
                </div>
              ) : (
                <X className="right dim" style={{ width: 14 }} />
              )}
            </div>
          );
        })}
      </div>
      <div
        className="mono"
        style={{
          fontSize: w < 415 ? 14 : 16,
          padding: 16,
          position: 'relative',
          ...(open && active ? enter(t, 28, 0) : {}),
        }}
      >
        <div className="line">
          <span className="dim">1</span>
          <span style={{ color: '#d0afff' }}>function</span>
          {open && active ? 'Nav' : 'Layout'}() {'{'}
        </div>
        <div className="line" style={{ marginTop: 10 }}>
          <span className="dim">2</span>
          <span className="blue"> return</span>
          {open && active ? '<Links />' : '<Nav />'}
        </div>
        <div className="line" style={{ marginTop: 10 }}>
          <span className="dim">3</span>
          {'}'}
        </div>
      </div>
      {save && (
        <div
          className="line green small"
          style={{ position: 'absolute', bottom: 12, right: 16, ...enter(t - 40, 0, 9) }}
        >
          <CheckCircle2 />
          Saved
        </div>
      )}
      {terminal && (
        <div
          style={{
            position: 'absolute',
            bottom: 0,
            left: 0,
            right: 0,
            padding: 14,
            height: 105,
            background: '#111114',
            borderTop: '1px solid #494951',
            ...offset(0, (1 - p) * 105),
          }}
        >
          <div className="line small dim">
            <Terminal />
            Terminal <Plus className="right" />
            <X />
          </div>
          <div className="line mono" style={{ marginTop: 17, ...enter(t - 120, 0, 6) }}>
            <GitBranch className="green" />
            main <ChevronRight />
            <span className="blue">▍</span>
          </div>
        </div>
      )}
    </Panel>
  );
}

export function Scene({ index }: { index: number }) {
  const frame = useCurrentFrame();
  const { width: w } = useVideoConfig();
  const t = ((frame - 24) * 1000) / 60;
  const props = { index, t, w };
  return (
    <div className="screen" style={{ fontSize: w < 420 ? 16 : 18 }}>
      {index < 7 ? (
        <Composer {...props} />
      ) : index < 14 ? (
        <Reply {...props} />
      ) : index < 21 ? (
        <ChatList {...props} />
      ) : index < 28 ? (
        <Workspace {...props} />
      ) : (
        <Work {...props} index={index - 28} />
      )}
    </div>
  );
}
