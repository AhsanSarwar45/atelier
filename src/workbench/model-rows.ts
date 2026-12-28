/**
 * Which row of a provider's model list a saved model is on.
 *
 * The server keeps a chat, and the starred default, on the exact model a row
 * ran when it was picked, because the provider can move the row's own value to
 * another model with a CLI update (server/src/workbench/model_rows.rs, which
 * matches the same way).
 */
import { PROVIDER_DEFAULT_MODEL, type ModelChoice } from '@/workbench/protocol';

/** The row called `model`, else the row that runs it. */
export function modelRow(models: ModelChoice[], model: string | null | undefined): ModelChoice | undefined {
  if (!model) return undefined;
  return (
    models.find((row) => row.value === model) ??
    models.find((row) => row.value !== PROVIDER_DEFAULT_MODEL && row.resolvedModel === model)
  );
}

/** The default model as `provider-defaults` answers it: a row of the account's list. */
export interface DefaultModel {
  value: string;
  resolvedModel: string;
  displayName: string;
}

/** An account's defaults, as `provider-defaults` answers them. */
export interface ProviderDefaultsReply {
  /** The saved model as the provider's file names it. */
  model: string | null;
  /** The model a new chat runs: the saved one, or the provider's own default. */
  defaultModel?: DefaultModel | null;
  effort: string | null;
  permissionMode: string | null;
}

/** The value of the saved model in the account's list, or its saved name when the list lacks it. */
export function savedModel({ model, defaultModel: row }: ProviderDefaultsReply): string | null {
  return row && [row.value, row.resolvedModel, row.displayName].includes(model ?? '') ? row.value : model;
}

/**
 * The value of the starred row. This list and the one the star was answered from
 * can be from either side of a CLI update, where the same model has another
 * name, so the row that runs the starred model goes before the row of that name.
 */
export function starredRow(models: ModelChoice[], starred: DefaultModel | null | undefined): string | null {
  if (!starred) return null;
  const named = models.find((row) => row.value === starred.value);
  if (named && (named.value === PROVIDER_DEFAULT_MODEL || (named.resolvedModel ?? named.value) === starred.resolvedModel)) {
    return named.value;
  }
  return (modelRow(models, starred.resolvedModel) ?? named)?.value ?? starred.value;
}
