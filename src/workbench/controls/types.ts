import type { Ability } from '@/workbench/provider-list';

/** Who may take an action: the agent itself, only the user, or the user after confirming. */
export type ControlActor = 'agent' | 'user' | 'confirm';

interface ControlText {
  id: string;
  title: string;
  summary: string;
  /** The page that shows the control, with `{param}` placeholders. */
  link: string;
  example: Record<string, string>;
  actions: Array<{ id: string; label: string; actor: ControlActor; command: string }>;
}

/** A control as the app has it. */
export interface AppControl extends ControlText {
  /** Every param is required unless `optional`; `values` lists the ones it may take. */
  params: Array<{ name: string; values?: string[]; optional?: boolean }>;
}

/**
 * A control as the server lists it, which names no provider. `can` is what a
 * provider must be able to do: to have the control, or to be the param.
 */
export interface ListedControl extends ControlText {
  can?: Ability;
  params: Array<{ name: string; values?: string[]; can?: Ability; optional?: boolean }>;
}
