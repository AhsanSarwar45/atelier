/**
 * What a source of search results gives the shared search (bw-21a2.6).
 *
 * The chats, the board and the files are searched the same way and look the
 * same: a box that is the query, controls that write into it, a list of
 * matches each with the places in it that matched, and an agent to ask in
 * plain words. What differs is supplied here: the keys, how a page is found,
 * how each match and each place in it is drawn, and where opening one goes.
 */
import type { ReactNode } from 'react';

import type { Grammar } from '@/search/syntax';

export interface Segment {
  text: string;
  mark?: boolean;
}

export interface Choice {
  value: string;
  label: string;
  /** Other words a query may use for it. */
  also?: string[];
}

/** A menu that writes one key. */
export interface FilterSpec {
  key: string;
  label: string;
  choices: Choice[];
}

export type DataAttributes = Record<`data-${string}`, string>;

/** One row that Enter or a click opens. */
export interface Place {
  key: string;
  testId: string;
  attrs?: DataAttributes;
  className?: string;
  body: ReactNode;
  open: () => void;
}

/** One match: its own row, then the places in it that matched. */
export interface Group {
  key: string;
  testId: string;
  attrs?: DataAttributes;
  head: Place;
  places: Place[];
}

export interface Page<Item> {
  items: Item[];
  next: number | null;
}

/** Something to type, and what it does: `-word`, "Leave out". */
export interface Tip {
  example: string;
  meaning: string;
}

export interface WordsSearch<Item> {
  /** What is searched, said to a screen reader: "Search every conversation". */
  label: string;
  placeholder: string;
  /** Said when nothing matched: "No chats." */
  nothing: string;
  grammar: Grammar;
  /**
   * What the box already says when the search opens, or nothing for a box that
   * opens empty. It is ordinary text from there on: a source that searches
   * where the user is standing seeds that place, and deleting the word widens
   * the search again.
   */
  seed?: string;
  /** The parts `in:` can aim words at. */
  scopes: Choice[];
  filters: FilterSpec[];
  /** What can be typed that no control writes, shown on an empty box. */
  tips: Tip[];
  /** The orders offered, the first the default; none for a source with one order. */
  sorts: Choice[];
  find: (q: string, sort: string, cursor: number) => Promise<Page<Item>>;
  groups: (items: Item[]) => Group[];
}

/** One thing an agent found, with why, and where in it when it said. */
export interface Found {
  reason: string;
  at: string | null;
  [field: string]: unknown;
}

export interface AskSearch<Thing extends Found = Found> {
  label: string;
  placeholder: string;
  nothing: string;
  /** Where the question is posted; it answers with one JSON event per line. */
  url: string;
  /** Anything else the source's ask needs beside the question, given the filters set in the box. */
  body?: (filters: string) => Record<string, unknown>;
  /** The found thing's row. The reason is drawn under it. */
  row: (found: Thing) => Place;
}

export interface SearchSource<Item, Thing extends Found = Found> {
  words: WordsSearch<Item>;
  ask: AskSearch<Thing>;
}
