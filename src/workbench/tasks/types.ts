/**
 * Tasks as the server hands them over (docs/tasks.md, "HTTP" and "Types").
 *
 * The plan and result shapes are written out per type so the card can draw
 * each one for what it is. They are read loosely: a field the server leaves
 * out is drawn as missing rather than taken as a broken task.
 */

import type { Note } from '@/workbench/notes';
import type { SessionState } from '@/workbench/protocol';
import type { CheckFlag } from '@/workbench/tasks/checks';

export const TASK_STATUSES = ['todo', 'in_progress', 'blocked', 'review', 'done', 'cancelled'] as const;
export type TaskStatus = (typeof TASK_STATUSES)[number];

export const TASK_TYPES = [
  'bug', 'feature', 'ui_change', 'ui_feature', 'ui_bug', 'render_bug', 'render_change', 'render_feature', 'optimization', 'plan', 'investigation',
  'refactor', 'tests', 'review', 'qa', 'docs', 'chore', 'general',
] as const;
export type TaskType = (typeof TASK_TYPES)[number];

export interface ListItem { id: string; text: string }
export interface Followup { type: string; title: string; why: string }

export interface BugPlan { symptom: string; repro_steps: string[]; expected: string; actual: string; suspected_area?: string }
export interface BugResult { root_cause: string; fix: string; proof: string; regression_checked: string[]; screens?: Screenshot[] }

/**
 * A screenshot on a `feature` or `bug` result: required when its commits
 * change visual files. `before` is left out for something new.
 */
export interface Screenshot { name: string; before?: string; after: string }

export interface FeaturePlan { outcome: string; criteria: ListItem[] }
export interface FeatureResult { criteria: Array<{ id: string; met: boolean; evidence: string; reason?: string }>; screens?: Screenshot[] }

export interface UiChangePlan { screens: Array<{ id: string; name: string; how_to_reach: string; change: string }> }
export interface UiChangeResult { screens: Array<{ id: string; before: string; after: string; notes?: string }> }

/** New work you can see on screen. `existed: true` marks a screen that was already there, which needs a before image too. */
export interface UiFeaturePlan { outcome: string; screens: Array<{ id: string; name: string; how_to_reach: string; shows: string; existed?: boolean }> }
export interface UiFeatureResult { screens: Array<{ id: string; after: string; before?: string; notes?: string }> }

/** New work you can see in a render: each scene from one camera, as for render_change. */
export interface RenderFeaturePlan {
  outcome: string;
  scenes: Array<{ id: string; name: string; scene: string; camera: string; shows: string; existed?: boolean; reference?: boolean }>;
}
export interface RenderFeatureResult { scenes: Array<{ id: string; after: string; before?: string; reference?: string; notes?: string }> }

/** A bug you can see: the bug fields, and the screens it shows on. Proved with before and after images. */
export interface VisualBugPlan extends BugPlan { screens: Array<{ id: string; name: string; how_to_reach: string }> }
export interface VisualBugResult { root_cause: string; fix: string; screens: Array<{ id: string; before: string; after: string; notes?: string }> }

/** A change to what a 3D scene renders: each scene from one camera. `reference: true` asks for a reference image too. */
export interface RenderChangePlan { scenes: Array<{ id: string; scene: string; camera: string; change: string; reference?: boolean }> }
export interface RenderChangeResult { scenes: Array<{ id: string; before: string; after: string; reference?: string; notes?: string }> }

export interface OptimizationTarget {
  id: string; name: string; metric: string; unit: string; baseline: number; target: number;
  how_measured: string; environment: string; higher_is_better?: boolean;
}
export interface OptimizationPlan { targets: OptimizationTarget[] }
export interface OptimizationOutcome {
  id: string; before: number; after: number; runs: number;
  /** Worked out by the server; recomputed here when it is absent. */
  met?: boolean;
  why_faster?: string; failure_reason?: string;
}
export interface OptimizationResult { method: string; targets: OptimizationOutcome[] }

export interface PlanPlan { question: string; scope: string; constraints: string[] }
export interface PlanResult { document: string; decisions: string[]; open_questions: string[]; proposed_tasks: Followup[] }

export interface InvestigationPlan { questions: ListItem[] }
export interface InvestigationResult {
  answers: Array<{ id: string; answer: string; evidence: string[]; confidence: 'low' | 'medium' | 'high'; recommendation?: string }>;
}

export interface RefactorPlan { change: string; reason: string; invariants: ListItem[] }
export interface RefactorResult { invariants: Array<{ id: string; how_verified: string }>; files_changed: number | string; net_lines: number | string; deviations: string[] }

export interface TestsPlan { behaviors: ListItem[] }
export interface TestsResult { behaviors: Array<{ id: string; test_path: string; test_name: string; fails_without_code: boolean; reason?: string }> }

export interface ReviewPlan { target: string; focus: string[] }
export interface ReviewFinding { severity: 'high' | 'medium' | 'low'; location: string; summary: string; failure_scenario: string }
export interface ReviewResult { verdict: 'approve' | 'changes_needed'; findings: ReviewFinding[] }

export interface QaPlan { scenarios: Array<{ id: string; steps: string[]; expected: string }> }
export interface QaResult { scenarios: Array<{ id: string; passed: boolean; evidence: string; notes?: string }> }

export interface DocsPlan { audience: string; pages: Array<{ id: string; path: string; change: string }> }
export interface DocsResult { pages: Array<{ id: string; path: string; what_changed: string }> }

export interface ChorePlan { steps: ListItem[] }
export interface ChoreResult { steps: Array<{ id: string; done: boolean; output?: string; reason?: string }> }

export interface GeneralPlan { outcome: string; done_when: ListItem[] }
export interface GeneralResult { done_when: Array<{ id: string; met: boolean; evidence: string; reason?: string }> }

/** The fields every finished task carries beside its type's own result. */
export interface SharedDone { summary?: string; commits?: string[]; followups?: Followup[] }

export interface Task {
  projectId: string;
  number: number;
  type: TaskType | string;
  title: string;
  why: string;
  status: TaskStatus;
  sessionId: string | null;
  sessionTitle?: string | null;
  createdBy?: string | null;
  plan: Record<string, unknown>;
  /**
   * The agent's reason for each type it could have picked, its own type's
   * first among them (docs/tasks.md, "Task types"). Absent on tasks made
   * before reasons were asked for, or by the user.
   */
  decisions?: Record<string, string> | null;
  /**
   * The built-in type whose plan and result the task follows: its own type,
   * or `general` for a type the install or project made.
   */
  shape?: TaskType | string;
  result: (Record<string, unknown> & SharedDone) | null;
  unmetCriteria: boolean;
  blocked: { cause: string; needed_to_resume: string } | null;
  cancelReason: string | null;
  pendingAmend: Record<string, unknown> | null;
  /**
   * Plan items checked while in progress (`atelier task check`), shaped like
   * the type's result list, e.g. `{criteria: [...]}`. Cleared once done, when
   * the result holds them (docs/tasks.md, "Checking items").
   */
  checks?: Record<string, unknown> | null;
  createdAt: number;
  updatedAt: number;
  startedAt: number | null;
  finishedAt: number | null;
  /**
   * For a done task with commits: whether every commit is in the base branch
   * (docs/tasks.md, "Merging"). Null when there is nothing to say; absent on
   * a card printed by the CLI.
   */
  merged?: boolean | null;
  /** The latest review, identified by the submission event in this task's history. */
  review?: { submission: number; approved: boolean } | null;
  /** Permission to merge into a checkout with uncommitted changes. */
  mergePermission?: { id: string; branch: string } | null;
  /**
   * The grid cells the task references, with their live states. A cell does
   * not depend on the task.
   */
  cells?: TaskCell[];
  /**
   * What the referenced cells make up, when they are one whole row, column or
   * grid (`Glare row · 5 cells`). Null or absent when they are not.
   */
  claimShape?: ClaimShape | null;
  /** Notes the user or any agent left on the task, oldest first. */
  notes?: Note[];
  /** Whether the plan carries checks the server runs (docs/tasks.md, "Checks"). */
  checked?: boolean;
  /** What the server ran of each item's checks: `{ITEM: {CHECK: run}}`. */
  checkRuns?: Record<string, Record<string, Record<string, unknown>>> | null;
  /** Which items their checks tick. */
  checkMet?: Record<string, boolean> | null;
  /** What the server found worth the user's eye: weak checks, checks that prove nothing, skips. */
  checkFlags?: CheckFlag[] | null;
  /** Each benchmark's start-of-task numbers: `{ITEM: {CHECK: {p50, samples}}}`. */
  checkBaseline?: Record<string, Record<string, { p50: number; samples?: number[] }>> | null;
  startCommit?: string | null;
  /** The project's test command as it ran at done. */
  testCommandRun?: Record<string, unknown> | null;
}

/** A task's cells as one row, one column or one whole grid. */
export interface ClaimShape {
  grid: string;
  kind: 'row' | 'col' | 'grid';
  /** The row's or column's id; the grid's slug for a whole grid. */
  id: string;
  name: string;
  count: number;
}

/** One grid cell a task references. `state` is null if the cell has been removed. */
export interface TaskCell {
  grid: string;
  row: string;
  col: string;
  state: string | null;
  reason: string | null;
}

/** Where a proposal stands: waiting, or the user's answer. */
export type ProposalStatus = 'pending' | 'created' | 'just_do_it' | 'cancelled' | 'changes_requested' | 'superseded';

/** The user's answers to a proposal; `changes` carries a note. */
export type ProposalChoice = 'create' | 'just_do_it' | 'cancel' | 'changes';

/**
 * A task an agent asked the user about (`atelier task propose`). Not a task:
 * it has no number until the user says Create task.
 */
export interface TaskProposal {
  projectId: string;
  id: number;
  sessionId: string;
  type: TaskType | string;
  title: string;
  why: string;
  plan: Record<string, unknown>;
  /**
   * The agent's reason for each type it could have picked, its own type's
   * first among them (docs/tasks.md, "Task types"). Absent on tasks made
   * before reasons were asked for, or by the user.
   */
  decisions?: Record<string, string> | null;
  /**
   * The built-in type whose plan and result the task follows: its own type,
   * or `general` for a type the install or project made.
   */
  shape?: TaskType | string;
  status: ProposalStatus;
  /** What the user asked to change, once they said Request changes. */
  note?: string | null;
  /** The task it became, once the user said Create task. */
  taskNumber: number | null;
  createdAt: number;
  decidedAt: number | null;
  /** The grid cells the proposed task would claim. */
  cells?: Array<{ grid: string; row: string; col: string }> | null;
  /** The lint's notes on how the proposed checks are written. */
  checkFlags?: CheckFlag[] | null;
}

export type TaskEventKind =
  | 'created' | 'started' | 'checked' | 'blocked' | 'unblocked' | 'amended' | 'amend_undone' | 'amend_proposed' | 'amend_approved'
  | 'amend_rejected' | 'done' | 'submitted' | 'approved' | 'reopened' | 'cancelled' | 'taken' | 'released';

export interface TaskEvent {
  seq: number;
  at: number;
  kind: TaskEventKind | string;
  sessionId: string | null;
  actor: 'agent' | 'owner';
  payload: unknown;
}

export interface TaskTypeInfo {
  name: string;
  code: boolean;
  review: boolean;
  plan: unknown;
  result: unknown;
  /** Made by the install or the project, not built in. */
  custom?: boolean;
  description?: string;
  /** The default items every task of the type answers. */
  items?: TaskTypeItem[];
  /** The ids of the library skills an agent reads before working a task of the type. */
  skills?: string[];
}

export interface TaskTypeItem { id: string; text: string; checks?: unknown[] }

/** `GET /api/workbench/task-types`: the types that are on, and those disabled. */
export interface TaskTypesListing {
  types: TaskTypeInfo[];
  /** Types disabled, by the install or the project. */
  off?: string[];
  /** Of those, the ones the install disabled, which a project cannot enable. */
  offInstall?: string[];
  /** The ids of the changes undone, by scope, so a change's card can say so. */
  undone?: Partial<Record<'install' | 'project', string[]>>;
  /** The library's skills, which a type may name. */
  library?: LibrarySkill[];
}

export interface LibrarySkill { id: string; name: string; description: string }

/** A change to a scope's task types (catalog.rs `change`), or the user's undo. */
export type TaskTypesChange =
  | { action: 'disable' | 'enable'; scope: 'install' | 'project'; name: string; item?: string }
  | { action: 'edit'; scope: 'install' | 'project'; name: string; skills: string[] }
  | { action: 'undo'; scope: 'install' | 'project'; id?: string };

/**
 * The `taskTypes` chat widget: the card a types change prints, with the
 * change's id for the user's Undo.
 */
export interface TaskTypesWidget {
  type: 'taskTypes';
  title?: string;
  projectId: string;
  scope: 'install' | 'project';
  summary: string;
  change: string;
}

/**
 * What one change recorded, beside the task as it stood after it: the
 * event's payload without the plans and the full entry, e.g. a check's
 * `{item, met, reason}` or a block's `{cause, needed_to_resume}`. Absent on
 * cards printed before it existed.
 */
export type TaskEventDetail = Record<string, unknown>;

export type OwnerAction = 'approve' | 'approve_merge' | 'reopen' | 'undo_amend' | 'cancel' | 'release' | 'note';

/**
 * The `task` chat widget: the card printed by every `atelier task` change, or
 * by `atelier task propose` the draft with the user's three buttons.
 */
export type TaskWidget =
  | { type: 'task'; title?: string; event: string; task: Task; proposal?: undefined; detail?: TaskEventDetail }
  | { type: 'task'; title?: string; event: 'propose'; proposal: TaskProposal; task?: undefined };

export const STATUS_LABEL: Record<TaskStatus, string> = {
  todo: 'Todo',
  in_progress: 'In progress',
  blocked: 'Blocked',
  review: 'In review',
  done: 'Done',
  cancelled: 'Cancelled',
};

export const TYPE_LABEL: Record<TaskType, string> = {
  bug: 'Bug',
  feature: 'Feature',
  ui_change: 'UI change',
  ui_feature: 'UI feature',
  ui_bug: 'UI bug',
  render_bug: 'Render bug',
  render_change: 'Render change',
  render_feature: 'Render feature',
  optimization: 'Optimization',
  plan: 'Plan',
  investigation: 'Investigation',
  refactor: 'Refactor',
  tests: 'Tests',
  review: 'Review',
  qa: 'QA',
  docs: 'Docs',
  chore: 'Chore',
  general: 'General',
};

/** `visual_bug` was split into `ui_bug` and `render_bug`; a task card saved in a
 * chat before then still names it, and it was always a bug on a screen. */
export const LEGACY_TYPES: Readonly<Record<string, TaskType>> = { visual_bug: 'ui_bug' };

export const typeLabel = (type: string): string => TYPE_LABEL[(LEGACY_TYPES[type] ?? type) as TaskType] ?? type;

/** Whether an optimization target was reached, from the numbers alone. */
export function targetMet(target: Pick<OptimizationTarget, 'target' | 'higher_is_better'>, after: number): boolean {
  return target.higher_is_better ? after >= target.target : after <= target.target;
}

/** The line a follow-up puts in the composer to become a task. */
export function followupLine(item: Followup): string {
  return `@task ${item.type}: ${item.title} — ${item.why}`;
}

/** A chat that is not running: its in-progress task is shown as paused. */
export function sessionStopped(state: SessionState | undefined): boolean {
  return state === 'stopped' || state === 'errored' || state === 'dormant';
}
