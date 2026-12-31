/**
 * A project's settings: the same screen as Settings, over the project, with
 * the page in the address (`&settings=<id>`) and its tab in `&ptab=`. The
 * pages are listed in settings-map.ts and drawn by project-page.tsx.
 */
'use client';

import { useProjectPage, type ProjectPageProps } from '@/components/settings/project-page';
import type { SettingsHit } from '@/components/settings/settings-map';
import { SettingsScreen } from '@/components/settings/settings-screen';

export interface ProjectSettingsScreenProps extends ProjectPageProps {
  onOpen: (section: string | null) => void;
  /** Opens the place of a search result. */
  onHit: (hit: SettingsHit) => void;
  /** Where the arrow goes when nothing of ours is behind. */
  backHref: string;
  /** How many entries this visit to the settings pushed, so the arrow steps over all of them. */
  backSteps?: number | (() => number);
}

export function ProjectSettingsScreen({ onOpen, onHit, backHref, backSteps, ...of }: ProjectSettingsScreenProps) {
  const page = useProjectPage(of);
  return <SettingsScreen {...page} title={of.projectName} backHref={backHref} backSteps={backSteps} onOpen={onOpen} onHit={onHit} />;
}
