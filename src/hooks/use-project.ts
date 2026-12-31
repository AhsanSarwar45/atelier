"use client";

import { useState, useEffect, useCallback, useRef } from "react";

import * as api from "@/lib/api";
import { getProjectsWithTags, type Project, type Tag } from "@/lib/db";

export interface ProjectWithTags extends Project {
  tags: Tag[];
}

interface UseProjectResult {
  project: ProjectWithTags | null;
  isLoading: boolean;
  error: Error | null;
  refetch: () => Promise<void>;
}

/**
 * Hook to fetch a single project by ID from SQLite
 *
 * @param projectId - The ID of the project to fetch
 * @param aside - It is shown beside something else, such as in a chat: an archived one is found too, and it does not count as opened
 * @returns Object containing project data, loading state, error, and refetch function
 */
export function useProject(projectId: string | null, { aside = false }: { aside?: boolean } = {}): UseProjectResult {
  // The API returns every project. Keep that response so a route change
  // selects its own folder immediately, even while the list refreshes.
  const [projects, setProjects] = useState<ProjectWithTags[]>([]);
  const [loaded, setLoaded] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ id: string; error: Error } | null>(null);
  const generation = useRef(0);
  const touchedProjectIdRef = useRef<string | null>(null);

  const fetchProject = useCallback(async () => {
    const request = ++generation.current;
    setLoaded(null);
    setFailure(null);
    if (!projectId) return;

    try {
      const data = await getProjectsWithTags(aside);
      if (request !== generation.current) return;
      setProjects(data);
      if (!data.some((row) => row.id === projectId)) {
        throw new Error(`Project not found: ${projectId}`);
      }
      if (!aside && touchedProjectIdRef.current !== projectId) {
        touchedProjectIdRef.current = projectId;
        api.projects.touch(projectId).catch((err) => {
          console.warn(`Failed to touch project ${projectId}:`, err);
        });
      }
    } catch (err) {
      if (request !== generation.current) return;
      setFailure({
        id: projectId,
        error: err instanceof Error ? err : new Error("Failed to fetch project"),
      });
    } finally {
      if (request === generation.current) setLoaded(projectId);
    }
  }, [projectId, aside]);

  useEffect(() => {
    void fetchProject();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a counter: the newest request is the one to give up
    return () => { generation.current++; };
  }, [fetchProject]);

  const error = failure?.id === projectId ? failure.error : null;
  return {
    project: error ? null : projects.find((row) => row.id === projectId) ?? null,
    isLoading: loaded !== projectId,
    error,
    refetch: fetchProject,
  };
}
