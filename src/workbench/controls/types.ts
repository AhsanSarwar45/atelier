/** Who may take an action: the agent itself, only the user, or the user after confirming. */
export type ControlActor = 'agent' | 'user' | 'confirm';

export interface AppControl {
  id: string;
  title: string;
  summary: string;
  keywords: string[];
  /** Every param is required unless `optional`; `values` lists the ones it may take. */
  params: Array<{ name: string; values?: string[]; optional?: boolean }>;
  /** The page that shows the control, with `{param}` placeholders. */
  link: string;
  example: Record<string, string>;
  actions: Array<{ id: string; label: string; actor: ControlActor; command: string }>;
}

export type AppControls = readonly AppControl[];
