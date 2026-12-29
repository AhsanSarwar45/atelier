/**
 * The kinds of notification, in the order Settings > Notifications lists them.
 *
 * The server names the kind of each notification (`notice.rs`) and sends a
 * device only the kinds it wants (`push.rs`). Both sides are held to
 * `server/tests/fixtures/notification-kinds.json`.
 */
export interface NotificationKind {
  kind: string;
  label: string;
  description?: string;
  /** What else the settings search finds it by. */
  words: string;
}

/** Something waits for the user. */
export const NEEDS_ACTION: NotificationKind[] = [
  { kind: 'permission', label: 'Permission requests', words: 'approval approve tool alert' },
  { kind: 'question', label: 'Questions', words: 'ask answer alert' },
  { kind: 'plan', label: 'Plan approvals', words: 'approve proposed alert' },
  { kind: 'error', label: 'Errors', words: 'failed stopped alert' },
  { kind: 'review', label: 'Task reviews', words: 'approve done alert' },
  { kind: 'proposal', label: 'Task proposals', words: 'create plan change alert' },
  { kind: 'merge', label: 'Merge permission', words: 'branch task approve alert' },
  { kind: 'root-access', label: 'Root access requests', words: 'sudo grant approve alert' },
  { kind: 'worker', label: 'Worker requests', description: 'Already sent to the worker’s orchestrator', words: 'orchestrator subagent alert' },
];

/** News that asks nothing of the user. */
export const UPDATES: NotificationKind[] = [
  { kind: 'finished', label: 'Finished responses', words: 'reply completed ready alert' },
  { kind: 'video', label: 'High-scoring videos', description: 'New videos in Sift', words: 'score alert' },
];

/** A worker's request reaches its orchestrator, so the user enables this kind themselves. */
export const OFF_BY_DEFAULT = ['worker'];

/**
 * What the server and the Android app are told. `needsAction` and `updates`
 * are for an app from before there were kinds, which reads only those two.
 */
export function wantedKinds(off: string[]) {
  const some = (kinds: NotificationKind[]) => kinds.some(({ kind }) => !off.includes(kind));
  return { needsAction: some(NEEDS_ACTION), updates: some(UPDATES), off };
}
