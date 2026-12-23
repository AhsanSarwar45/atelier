'use client';

import { useMemo } from 'react';

import { grids as gridsApi } from '@/lib/api';
import type { CellDetail, GridDetail, GridsList } from '@/workbench/grids/types';
import { changes, useSynced } from '@/workbench/synced';

export interface Read<T> {
  data: T | null;
  /** False until the first answer, so a screen can tell "none" from "not yet". */
  loaded: boolean;
  error: Error | null;
  refetch: () => void;
}

// The last answer of each read. A long chat unmounts the cards far from the
// screen, and a card drawn again must start from what it last read: starting
// empty draws its stored copy, which changes its height when the read returns
// and makes a chat pinned to the bottom scroll it out and back in, over and over.
const lastRead = new Map<string, unknown>();

/**
 * One read kept equal to the server's by the synced store (synced.ts): read
 * again whenever the change feed names the project's grids, and its tasks
 * too when `alsoTasks`, since a claim moves with them. Any grid of the
 * project counts, not only the one read: a reference row shows another
 * grid's cells.
 */
function useLiveRead<T>(projectId: string | null, key: string | null, read: (() => Promise<T>) | null, alsoTasks = false): Read<T> {
  const matches = projectId
    ? alsoTasks ? changes.any(changes.grids(projectId), changes.tasks(projectId)) : changes.grids(projectId)
    : () => false;
  const known = key !== null && lastRead.has(key);
  const state = useSynced<T | null>(
    key && read ? key : null,
    matches,
    async () => {
      const found = await read!();
      lastRead.set(key!, found);
      return found;
    },
    known ? (lastRead.get(key!) as T) : null,
  );
  const { data, error, refetch } = state;
  const loaded = state.loaded || known;
  return useMemo(() => ({ data, loaded, error, refetch }), [data, loaded, error, refetch]);
}

/** A project's grids and templates, kept current. */
export function useGrids(projectId: string | null): Read<GridsList> {
  return useLiveRead(
    projectId,
    projectId ? `grids:${projectId}` : null,
    projectId ? () => gridsApi.list(projectId) : null,
  );
}

/** One grid's rows, columns and cells, kept current. */
export function useGrid(projectId: string | null, slug: string | null): Read<GridDetail> {
  return useLiveRead(
    projectId,
    projectId && slug ? `grid:${projectId}:${slug}` : null,
    projectId && slug ? () => gridsApi.get(projectId, slug) : null,
    true,
  );
}

/** One cell as it stands now, read again whenever the project's grids change. */
export function useCell(projectId: string, slug: string, row: string, col: string): Read<CellDetail> {
  const state = useSynced<CellDetail | null>(
    `cell:${projectId}:${slug}:${row}:${col}`,
    changes.grids(projectId),
    () => gridsApi.cell(projectId, slug, row, col),
    null,
  );
  return state;
}
