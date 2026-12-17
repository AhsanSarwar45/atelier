/**
 * Watcher notes have their own switch in the chat's filter, with one switch
 * under it for each watcher that spoke in this chat, so the user can hide
 * every watcher or only one.
 */
import { expect, it } from 'vitest';

import { EVERYTHING, flip, kindOf, showing, treeOf, WATCHERS, watcherKind, YOU, type KindNode } from '@/workbench/message-filter';
import type { TranscriptItem } from '@/workbench/use-session';

let next = 0;
const typed = (text: string): TranscriptItem =>
  ({ kind: 'message', id: `m${++next}`, role: 'user', text, images: [], done: true, parentId: null }) as TranscriptItem;
const note = (id: string, name: string): TranscriptItem =>
  ({
    kind: 'message',
    id: `m${++next}`,
    role: 'user',
    text: `${name} notes\n\n- x`,
    images: [],
    done: true,
    parentId: null,
    from: { kind: 'watcher', label: `${name} notes`, watcher: { session: 's', id } },
  }) as TranscriptItem;
/** Two watchers' notes merged into one message by the queue. */
const merged = (): TranscriptItem =>
  ({
    kind: 'message',
    id: `m${++next}`,
    role: 'user',
    text: 'two notes',
    images: [],
    done: true,
    parentId: null,
    from: { kind: 'watcher', label: '2 messages: Drift guard notes, Verification guard notes', watcher: { session: 's', id: 'drift' }, watchers: [{ session: 's', id: 'drift' }, { session: 's', id: 'verification' }] },
  }) as TranscriptItem;

const find = (tree: KindNode[], id: string): KindNode | undefined => {
  for (const node of tree) {
    if (node.id === id) return node;
    const below = find(node.children, id);
    if (below) return below;
  }
  return undefined;
};

it('files a watcher note under its watcher, not under what the user typed', () => {
  expect(kindOf(note('verification', 'Verification guard'))).toBe(watcherKind('verification'));
  expect(kindOf(typed('hello'))).toBe(YOU);
});

it('lists one switch per watcher that spoke in this chat, named and counted', () => {
  const items = [typed('go'), note('verification', 'Verification guard'), note('verification', 'Verification guard'), note('drift', 'Drift guard')];
  const tree = treeOf(items);
  const group = find(tree, WATCHERS);
  expect(group?.label).toBe('Watchers');
  expect(group?.count).toBe(3);
  expect(group?.children.map((child) => [child.label, child.count])).toEqual([
    ['Drift guard', 1],
    ['Verification guard', 2],
  ]);
  expect(find(tree, YOU)?.count).toBe(1);
});

it('hides one watcher while the others stay', () => {
  const items = [note('verification', 'Verification guard'), note('drift', 'Drift guard'), typed('go')];
  const tree = treeOf(items);
  const off = flip(EVERYTHING, find(tree, watcherKind('verification'))!, tree);
  const shown = showing(items, off).map((item) => (item.kind === 'message' ? item.text : ''));
  expect(shown).toEqual(['Drift guard notes\n\n- x', 'go']);
  const allOff = flip(EVERYTHING, find(tree, WATCHERS)!, tree);
  expect(showing(items, allOff).map((item) => (item.kind === 'message' ? item.text : ''))).toEqual(['go']);
});

it('counts a merged message under the first watcher, and still names each watcher that spoke', () => {
  const tree = treeOf([merged()]);
  expect(find(tree, watcherKind('drift'))?.count).toBe(1);
  expect(find(tree, WATCHERS)?.children.map((child) => child.id)).toContain(watcherKind('verification'));
});

it('draws no watcher group in a chat no watcher spoke in', () => {
  expect(find(treeOf([typed('go')]), WATCHERS)).toBeUndefined();
});
