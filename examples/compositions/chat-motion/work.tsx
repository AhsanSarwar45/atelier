import {
  Bot,
  Check,
  ChevronRight,
  Circle,
  CircleCheck,
  CircleDot,
  Columns2,
  Copy,
  FileCode2,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  GripVertical,
  ListChecks,
  Maximize,
  Minus,
  MousePointer2,
  Pencil,
  Play,
  Plus,
  RotateCcw,
  Rows2,
  Search,
  Workflow,
  ZoomIn,
} from 'lucide-react';
import { Easing, interpolate } from 'remotion';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';

const blue = '#85bfff',
  green = '#67e6a3',
  gray = '#52525b',
  violet = '#c1a4ff';
const progress = (t: number, duration = 460, delay = 0) =>
  interpolate(t, [delay, delay + duration], [0, 1], {
    extrapolateLeft: 'clamp',
    extrapolateRight: 'clamp',
    easing: Easing.bezier(0.35, 0.02, 0.16, 1),
  });
const pulse = (p: number) => Math.sin(Math.PI * p);
const pop = (p: number) => ({ transform: `scale(${1 + 0.24 * pulse(p)}) rotate(${-6 * pulse(p)}deg)` });
const center = { display: 'flex', alignItems: 'center', justifyContent: 'center' };
const heading = { fontSize: 20, fontWeight: 600 };

type Shot = { index: number; t: number; w: number };

function Agents({ index, t, w }: Shot) {
  const p = progress(t, 510),
    end = progress(t, 240, 350);
  if (index === 0)
    return (
      <>
        <div className="line">
          <Bot className="blue" />
          <b>Subagents</b>
        </div>
        <div style={{ position: 'relative', height: 148 }}>
          <Panel
            className="line"
            style={{
              height: 84,
              paddingLeft: 55,
              opacity: 1 - p,
              transformOrigin: 'left bottom',
              transform: `translateY(${32 * p}px) scale(${1 - 0.18 * p})`,
            }}
          >
            <div>
              <b>Check keyboard shortcuts</b>
              <div className="small dim">Running · 24s</div>
            </div>
          </Panel>
          <Panel
            className="line"
            style={{
              position: 'absolute',
              top: 100 - 66 * p,
              left: 0,
              right: 0,
              height: 48,
              background: `rgba(103,230,163,${0.04 + 0.18 * pulse(end)})`,
            }}
          >
            <ChevronRight />
            <b>Show {p > 0.92 ? 3 : 2} completed</b>
            <CircleCheck className="right green" style={{ opacity: end, ...pop(end) }} />
          </Panel>
          <div
            style={{
              ...center,
              position: 'absolute',
              left: 12 + (w - 96) * p,
              top: 24 + 16 * p - 34 * pulse(p),
              width: 36,
              height: 36,
              color: green,
              background: '#17392d',
              borderRadius: '50%',
              opacity: 1 - end,
              transform: `scale(${1 + 0.3 * pulse(p)})`,
            }}
          >
            <Bot />
          </div>
        </div>
      </>
    );
  if (index === 1)
    return (
      <>
        <div className="line">
          <Workflow className="blue" />
          <b>Release workflow</b>
        </div>
        <Panel style={{ padding: '22px 0' }}>
          <div className="line" style={{ position: 'relative', height: 54, gap: 0 }}>
            <div style={{ position: 'absolute', height: 3, left: '16.67%', right: '16.67%', background: gray }} />
            <div
              style={{ position: 'absolute', height: 3, left: '16.67%', width: p * 33.33 + '%', background: blue }}
            />
            {[0, 1, 2].map((i) => (
              <div key={i} style={{ ...center, flex: 1, position: 'relative' }}>
                <div
                  style={{
                    ...center,
                    borderRadius: '50%',
                    width: 38,
                    height: 38,
                    background: '#19191f',
                    color: i === 0 ? green : i === 1 && p > 0.9 ? blue : '#aaa',
                    border: '2px solid currentColor',
                    ...pop(i === 1 ? end : 0),
                  }}
                >
                  {i === 0 && p > 0.05 ? <Check /> : i + 1}
                </div>
              </div>
            ))}
            <div
              style={{
                position: 'absolute',
                left: 16.67 + 33.33 * p + '%',
                marginLeft: -7,
                width: 14,
                height: 14,
                borderRadius: 10,
                background: blue,
                boxShadow: '0 0 15px #82caff',
                opacity: Math.min(1, pulse(p) * 4),
              }}
            />
          </div>
          <div className="line" style={{ gap: 0, textAlign: 'center' }}>
            {['Build', 'Test', 'Deploy'].map((label, i) => (
              <b key={label} style={{ flex: 1, color: i === (p > 0.85 ? 1 : 0) ? blue : '#d4d4d8' }}>
                {label}
              </b>
            ))}
          </div>
        </Panel>
        <div className="line small dim">
          <CircleDot className="blue" />
          {p > 0.85 ? 'Running tests' : 'Building the app'}
        </div>
      </>
    );
  const width = w - 38,
    x = width - 47,
    from = width * 0.39;
  const curve = (a: number) => a * a * (3 - 2 * a);
  return (
    <>
      <div className="line">
        <GitMerge color={violet} />
        <b>Merge into main</b>
        <Badge className="right" variant={p > 0.94 ? 'success' : 'secondary'} appearance="light">
          {p > 0.94 ? 'Merged' : 'Ready'}
        </Badge>
      </div>
      <Panel inset="none" style={{ overflow: 'hidden', padding: 0 }}>
        <svg style={{ display: 'block', width: '100%', height: 156 }} viewBox={`0 0 ${width} 156`}>
          <g fontSize="16" fill="currentColor">
            <text x="21" y="29">
              main
            </text>
            <text x="21" y="140">
              export
            </text>
          </g>
          <path d={`M22 48H${x}`} stroke={gray} strokeWidth="4" />
          <path
            d={`M38 48 C75 48 54 108 ${from} 108 H${from} C${from + (x - from) / 3} 108 ${x - (x - from) / 3} 48 ${x} 48`}
            fill="none"
            stroke={violet}
            opacity=".53"
            strokeWidth="4"
          />
          {[38, from].map((cx) => (
            <circle key={cx} cx={cx} cy="48" r="7" fill={blue} />
          ))}
          <circle cx={from} cy="108" r="7" fill={violet} />
          <circle cx={x} cy="48" r={14 + 12 * end} stroke={green} fill="none" opacity={1 - end} />
          <circle
            cx={from + (x - from) * p}
            cy={108 - 60 * curve(p)}
            r={9 + 3 * pulse(p)}
            fill={p > 0.96 ? green : violet}
            stroke="#1a1726"
            strokeWidth="3"
          />
        </svg>
      </Panel>
    </>
  );
}

function Task({ index, t }: Shot) {
  const p = progress(t, 410),
    q = progress(t, 260, 240),
    changed = p > 0.57;
  const create = index === 3,
    reopen = index === 6,
    check = index === 5;
  const label = create ? 'Create task' : reopen ? 'Reopen' : check ? 'Run checks' : 'Start task';
  const Icon = create ? Plus : reopen ? RotateCcw : check ? ListChecks : Play;
  const status =
    check || (!create && changed) ? 'In progress' : reopen ? 'In review' : create && !changed ? 'Proposal' : 'Todo';
  const color = reopen ? violet : check ? green : blue;
  return (
    <>
      <Panel
        style={{
          padding: 16,
          position: 'relative',
          overflow: 'hidden',
          boxShadow: `inset 0 0 0 2px ${color}${Math.round(210 * pulse(q))
            .toString(16)
            .padStart(2, '0')}`,
          transform: create
            ? `perspective(550px) rotateX(${-17 * pulse(p)}deg) translateY(${-8 * pulse(p)}px)`
            : 'none',
        }}
      >
        <div className="line">
          <b className="dim">{create && !changed ? 'New task' : '#42'}</b>
          <Badge
            variant={status === 'In progress' ? 'info' : 'secondary'}
            appearance="light"
            className="right"
            style={{ ...pop(q), fontSize: 14 }}
          >
            {status === 'In progress' ? <CircleDot /> : <Circle />}
            {status}
          </Badge>
        </div>
        <div style={{ ...heading, margin: '12px 0' }}>Export orders as CSV</div>
        {reopen ? (
          <div className="line small" style={{ color: violet, transform: `translateX(${-10 * pulse(p)}px)` }}>
            {changed ? (
              <>
                <Pencil />
                Reopened · Add the order date
              </>
            ) : (
              <>
                <CircleCheck />
                Ready for review
              </>
            )}
          </div>
        ) : (
          ['Include column headers', 'Keep the sort order'].map((text, i) => {
            const done = check && (i === 0 || changed);
            return (
              <div
                key={text}
                className="line"
                style={{
                  fontSize: 16,
                  height: 30,
                  transform: create ? `translateX(${(i + 1) * 14 * pulse(p)}px)` : 'none',
                }}
              >
                {done ? <CircleCheck color={green} style={pop(i ? q : 1)} /> : <Circle color={gray} />}
                {text}
              </div>
            );
          })
        )}
        {check && (
          <div style={{ height: 4, background: '#33333b', borderRadius: 3, marginTop: 10 }}>
            <div style={{ height: 4, borderRadius: 3, width: 50 + p * 50 + '%', background: green }} />
          </div>
        )}
        {index === 4 && (
          <div style={{ position: 'absolute', left: 0, top: 0, width: 4, height: p * 100 + '%', background: blue }} />
        )}
      </Panel>
      <div className="line" style={{ height: 38, justifyContent: 'flex-end' }}>
        {changed ? (
          <b className="line green" style={{ fontSize: 16, transform: `translateY(${10 * (1 - q)}px)` }}>
            <Check />
            {create ? 'Task created' : reopen ? 'Task reopened' : check ? '2 checks passed' : 'Task started'}
          </b>
        ) : (
          <Button size="sm" style={{ transform: `scale(${1 - 0.12 * pulse(p)})` }}>
            <Icon />
            {label}
          </Button>
        )}
      </div>
    </>
  );
}

function Files({ index, t, w }: Shot) {
  const p = progress(t, 440),
    q = progress(t, 260, 270);
  if (index === 7)
    return (
      <div style={{ position: 'relative', height: 215 }}>
        {['Staged changes', 'Changes'].map((text, i) => (
          <div className="line" key={text} style={{ position: 'absolute', top: i * 110, width: '100%' }}>
            <b>{text}</b>
            <Badge variant="secondary">{i ? (p > 0.8 ? 0 : 1) : p > 0.8 ? 1 : 0}</Badge>
          </div>
        ))}
        <Panel
          className="line mono"
          style={{
            position: 'absolute',
            top: 148 - 110 * p,
            left: 0,
            right: 0,
            height: 52,
            background: '#22232b',
            borderColor: p > 0.7 ? green : gray,
            transform: `translateX(${12 * pulse(p)}px) scale(${1 - 0.06 * pulse(p)})`,
          }}
        >
          <FileCode2 color={blue} />
          src/export.ts<span className="green right">M</span>
          {p > 0.7 ? <Minus /> : <Plus />}
        </Panel>
      </div>
    );
  if (index === 8)
    return (
      <>
        <div className="line">
          <FileCode2 color={blue} />
          <b>export.ts</b>
          <span className="line right small">
            {p > 0.5 ? (
              <>
                <Columns2 />
                Split
              </>
            ) : (
              <>
                <Rows2 />
                Unified
              </>
            )}
          </span>
        </div>
        <Panel
          inset="none"
          className="mono"
          style={{ position: 'relative', height: 156, overflow: 'hidden', padding: 0, fontSize: w < 430 ? 14 : 17 }}
        >
          {['const limit =', '−   100;', '+   200;', 'return limit;'].map((line, i) => {
            const second = i === 2;
            return (
              <div
                key={i}
                style={{
                  position: 'absolute',
                  whiteSpace: 'pre',
                  top: i * 38 - (i >= 2 ? 38 * p : 0),
                  left: second ? p * 50 + '%' : 0,
                  width: i === 1 || second ? 100 - p * 50 + '%' : '100%',
                  height: 38,
                  lineHeight: '38px',
                  paddingLeft: 14,
                  background: i === 1 ? '#49262e' : second ? '#153c30' : 'transparent',
                  color: i === 1 ? '#ff9fae' : second ? green : '#cad1dd',
                }}
              >
                {line}
              </div>
            );
          })}
          <div style={{ position: 'absolute', left: '50%', top: 0, width: 1, height: 114 * p, background: gray }} />
          <div
            style={{
              position: 'absolute',
              left: '50%',
              top: 0,
              paddingLeft: 14,
              lineHeight: '38px',
              opacity: q,
              color: '#cad1dd',
            }}
          >
            const limit =<br />
            <br />
            return limit;
          </div>
        </Panel>
      </>
    );
  if (index === 9)
    return (
      <>
        <div className="line">
          <FileCode2 color={blue} />
          <b>export.ts</b>
        </div>
        <Panel className="line" style={{ height: 66, position: 'relative', overflow: 'hidden' }}>
          <span className="mono" style={{ fontSize: w < 430 ? 15 : 17 }}>
            src/orders/export.ts
          </span>
          <div
            style={{
              position: 'absolute',
              inset: '10px 50px 10px 7px',
              background: '#75b4ff38',
              borderRadius: 5,
              transformOrigin: 'right',
              transform: `scaleX(${1 - p})`,
              opacity: pulse(p),
            }}
          />
          <span className="right line" style={pop(q)}>
            {p > 0.7 ? <Check color={green} /> : <Copy />}
          </span>
        </Panel>
        <div className="line green" style={{ height: 28, opacity: q, transform: `translateY(${14 * (1 - q)}px)` }}>
          <CircleCheck />
          Path copied
        </div>
      </>
    );
  return (
    <>
      <div className="line">
        <GitBranch className="blue" />
        <b>main</b>
        <span className="right small dim">{p > 0.8 ? 'Working tree clean' : '2 staged files'}</span>
      </div>
      <Panel style={{ position: 'relative', height: 138, padding: 16, overflow: 'hidden' }}>
        <div className="line" style={{ height: 44, transform: `translateY(${-6 * p}px)` }}>
          {p > 0.75 && <GitCommitHorizontal color={green} />}
          <b>Export orders as CSV</b>
        </div>
        <div
          style={{
            position: 'absolute',
            left: 16,
            right: 16,
            bottom: 14,
            opacity: 1 - p,
            transform: `translateY(${-26 * p}px) scaleX(${1 - 0.8 * p})`,
          }}
        >
          <Button style={{ width: '100%' }}>
            <GitCommitHorizontal />
            Commit
          </Button>
        </div>
        <div className="line green" style={{ opacity: q, transform: `translateX(${-24 * (1 - q)}px)` }}>
          <Check />
          Committed <span className="mono dim">a713d0c</span>
        </div>
        <div style={{ height: 4, background: green, width: p * 100 + '%', position: 'absolute', left: 0, bottom: 0 }} />
      </Panel>
    </>
  );
}

// Both exposures share a camera. The ridge and its reflection meet at the wipe.
function Mountains({ warm, zoom }: { warm: boolean; zoom: number }) {
  const sky = warm ? 'sunset' : 'mist';
  return (
    <svg
      viewBox="0 0 480 208"
      preserveAspectRatio="xMidYMid slice"
      style={{
        display: 'block',
        width: '100%',
        height: '100%',
        transform: `scale(${zoom})`,
        transformOrigin: '52% 43%',
      }}
    >
      <defs>
        <linearGradient id={sky} x2="0" y2="1">
          <stop stopColor={warm ? '#5f549f' : '#385575'} />
          <stop offset=".62" stopColor={warm ? '#ff9477' : '#9ac8d7'} />
          <stop offset=".78" stopColor={warm ? '#ffe1aa' : '#cee4e8'} />
          <stop offset="1" stopColor={warm ? '#a65a72' : '#486486'} />
        </linearGradient>
      </defs>
      <rect width="480" height="208" fill={`url(#${sky})`} />
      <circle cx="292" cy="77" r="35" fill={warm ? '#fff0c7' : '#e2f3fa'} />
      <path
        fill={warm ? '#9c566f' : '#6590a9'}
        d="M0 56L89 98L136 53L208 132L263 114L345 60L387 92L470 32L480 140H0Z"
      />
      <path fill={warm ? '#65456b' : '#406584'} d="M0 60L116 131L222 26L275 86L288 81L351 139H0Z" />
      <path fill={warm ? '#ffd6b7' : '#ecf6ff'} d="M159 89L222 26L271 82L238 61L249 86L211 57L192 77L200 57Z" />
      <path fill="#152942" opacity=".68" d="M222 26L275 86L288 81L351 139H258L215 94L241 111L206 68Z" />
      <path fill="#15324b" d="M0 84L55 95L118 130L201 140H0ZM480 78L413 92L330 128L280 140H480Z" />
      <path fill="#25324c" opacity=".48" d="M0 140H201L69 158L0 176ZM480 140H280L390 161L480 175Z" />
      {[0, 1, 2, 3, 4, 5, 6, 7].map((i) => (
        <path
          key={i}
          stroke="#ffe7c8"
          strokeWidth="1.7"
          opacity=".68"
          d={`M${273 + Math.sin(i) * 17} ${145 + 7 * i}h${22 + i * 3}`}
        />
      ))}
      <path fill="#111d31" d="M0 139L47 158L109 174L167 208H0ZM480 149L400 172L362 208H480Z" />
      {[18, 31, 58, 64, 89, 393, 412, 424, 447, 462].map((x) => (
        <path
          key={x}
          fill="#111d31"
          transform={`translate(${x} 185) scale(${0.48 + (x % 13) / 18})`}
          d="M0 -90L-11 -54H-6L-18 -24H-10L-22 0H22L10 -24H18L6 -54H11Z"
        />
      ))}
    </svg>
  );
}

function Comparison({ index, t }: Shot) {
  const p = progress(t, 550);
  const drag = index === 11;
  const zoom = drag ? 1 : index === 10 ? 1 + p : 2 - p;
  const split = drag ? 74 - 46 * p : 50;
  const Icon = drag ? Columns2 : index === 10 ? ZoomIn : Maximize;
  return (
    <>
      <div className="line">
        <Icon className="blue" />
        <b>{drag ? 'Compare' : 'Lake at dusk'}</b>
        <span className="right mono">{Math.round(zoom * 100)}%</span>
      </div>
      <div style={{ height: 198, overflow: 'hidden', position: 'relative', borderRadius: 10 }}>
        {[true, false].map((before) => (
          <div
            key={String(before)}
            style={{
              position: 'absolute',
              inset: 0,
              clipPath: before ? `inset(0 ${100 - split}% 0 0)` : `inset(0 0 0 ${split}%)`,
            }}
          >
            <Mountains warm={!before} zoom={zoom} />
          </div>
        ))}
        {['Before', 'After'].map((name, i) => (
          <Panel
            key={name}
            tone="media"
            inset="xs"
            className="small"
            style={{
              position: 'absolute',
              top: 9,
              [i ? 'right' : 'left']: 9,
              padding: '4px 9px',
              borderRadius: 6,
              background: '#18181bc9',
            }}
          >
            {name}
          </Panel>
        ))}
        <div
          style={{ ...center, position: 'absolute', insetBlock: 0, left: split + '%', width: 2, background: 'white' }}
        >
          <div
            style={{
              ...center,
              borderRadius: '50%',
              minWidth: 34,
              height: 34,
              background: 'white',
              color: '#171721',
              boxShadow: '0 2px 8px #18181b75',
              transform: `scale(${1 + 0.19 * pulse(p)})`,
            }}
          >
            <GripVertical />
          </div>
        </div>
        {drag ? (
          <MousePointer2
            fill="black"
            style={{ position: 'absolute', left: split + '%', top: '54%', width: 27, height: 27 }}
          />
        ) : (
          <div
            style={{
              ...center,
              position: 'absolute',
              right: 15,
              bottom: 14,
              color: 'white',
              background: '#18181bc9',
              borderRadius: 8,
              width: 36,
              height: 36,
              ...pop(p),
            }}
          >
            {index === 10 ? <Search /> : <RotateCcw />}
          </div>
        )}
      </div>
    </>
  );
}

export function Work(props: Shot) {
  if (props.index < 3) return <Agents {...props} />;
  if (props.index < 7) return <Task {...props} />;
  if (props.index >= 10 && props.index <= 12) return <Comparison {...props} />;
  return <Files {...props} />;
}
