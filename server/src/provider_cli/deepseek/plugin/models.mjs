// The models of an account, and the options of a chat.

import { credentialRef } from './dsh.mjs';
import { INVALID, Refused, SIGN_IN } from './rpc.mjs';

export const KEY = 'deepseek-official';
const ACCOUNT = 'deepseek-account';
/** `models.rs` starts on the same one. */
export const FIRST = 'deepseek-flash';

export const apiKey = credentialRef('DEEPSEEK_API_KEY');

/** The route that reaches DeepSeek: an API key's own, or the DeepSeek account's. None while nobody is signed in. */
export async function route(ctx) {
  if (await ctx.credentials.resolve(apiKey)) return KEY;
  const { status } = await ctx.deepseekAccount.getState();
  return status === 'credential-stored' ? ACCOUNT : undefined;
}

/** The route of a chat, which Atelier asks the user to sign in for. */
export async function signedIn(ctx) {
  const provider = await route(ctx);
  if (!provider) throw new Refused(SIGN_IN, 'This account is not signed in.');
  return provider;
}

/**
 * Why a turn ended, when dsh does not say it: it signs the account out when
 * DeepSeek no longer takes its token, and stops the agent without an error.
 */
export async function expired(ctx, reason) {
  if (reason !== 'aborted' || (await route(ctx))) return undefined;
  return { code: 'ACCOUNT_TOKEN_INVALID', message: 'The sign-in of this account has expired.' };
}

export async function models(ctx, provider) {
  const offered = await ctx.llm.listModels(provider).catch(() => []);
  return offered.length ? offered : ctx.llm.listModels(KEY);
}

const about = (ctx, { provider, model }) => ctx.llm.resolveModelInfo(provider, model).catch(() => undefined);

async function efforts(ctx, choice) {
  const { reasoning } = (await about(ctx, choice)) ?? {};
  return { known: reasoning?.efforts ?? [], usual: reasoning?.defaultEffort };
}

/** Why the chosen model cannot be sent this content, or nothing when it can. */
export async function unreadable(ctx, choice, content) {
  if (!content.some(({ type }) => type === 'image')) return undefined;
  const model = await about(ctx, choice);
  return model?.inputModalities?.includes('image') ? undefined : `${model?.name ?? choice.model} cannot read images.`;
}

/**
 * How full the context window may be before dsh compacts the conversation by
 * itself, reckoned as its `compaction-basic` does. None while it never does.
 */
export async function compactsAt(ctx, { provider, model, maxTokens } = {}) {
  const { config } = ctx.get('compaction') ?? {};
  if (!config?.auto || !model) return undefined;
  const { context, defaultMaxTokens } = (await about(ctx, { provider, model })) ?? {};
  if (!context) return undefined;
  const own = config.modelPolicies.find((one) => one.provider === provider && one.model === model);
  const ratio = own?.thresholdRatio ?? config.thresholdRatio;
  const spare = own?.headroomTokens ?? config.headroomTokens;
  const left = context.contextWindow - (maxTokens ?? defaultMaxTokens ?? 0) - spare;
  return Math.floor(Math.min(context.contextWindow * ratio, left));
}

export const name = (model) => model.name ?? model.id;

/** What Atelier's menus show for the chat. */
export async function options(ctx, choice) {
  const offered = await models(ctx, choice.provider);
  const { known, usual } = await efforts(ctx, choice);
  const row = (id, category, title, currentValue, values) => ({
    id,
    category,
    name: title,
    type: 'select',
    currentValue,
    options: values,
  });
  return [
    row('model', 'model', 'Model', choice.model, offered.map((model) => ({ value: model.id, name: name(model) }))),
    ...(known.length
      ? [
          row(
            'reasoning_effort',
            'thought_level',
            'Effort',
            choice.reasoningEffort ?? usual,
            known.map((effort) => ({ value: effort.id, name: effort.name ?? effort.id }))
          ),
        ]
      : []),
  ];
}

/** The choice after one option changes. A value that is not offered is refused by name. */
export async function changed(ctx, choice, option, value) {
  if (option === 'model') {
    const offered = await models(ctx, choice.provider);
    if (!offered.some((model) => model.id === value)) {
      throw new Refused(INVALID, `DeepSeek has no model named "${value}".`);
    }
    const next = { provider: choice.provider, model: value };
    const { known } = await efforts(ctx, next);
    const stays = known.some((effort) => effort.id === choice.reasoningEffort);
    return stays ? { ...next, reasoningEffort: choice.reasoningEffort } : next;
  }
  if (option === 'reasoning_effort') {
    const { known } = await efforts(ctx, choice);
    if (!known.some((effort) => effort.id === value)) {
      throw new Refused(INVALID, `${choice.model} has no effort level named "${value}".`);
    }
    return { ...choice, reasoningEffort: value };
  }
  throw new Refused(INVALID, `There is no option named "${option}".`);
}
