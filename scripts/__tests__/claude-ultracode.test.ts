import ts from 'typescript';
import { describe, expect, it } from 'vitest';

import { patchUltracode } from '../providers/claude/adapter/ultracode.mjs';

// The four upstream shapes the patch rewrites, cut down to what they do with
// effort: a new session builds the Effort option from the model's levels, a
// pick pins it at the flag layer, and a model switch rebuilds the option and
// clamps a pin the new model cannot run. Anchor text is copied verbatim from
// claude-agent-acp 0.73.0 (src/acp-agent.ts).
const upstream = `
type Option = { id: string; currentValue: string; options: Array<{ value: string; name: string; description?: string }> };
type Flags = { effortLevel?: string | null; ultracode?: boolean };
type Query = { applyFlagSettings(flags: Flags): Promise<void>; getSettings?(): Promise<unknown> };
type Session = { query: Query; configOptions: Option[]; modes: string[]; fastModeDisabledReason?: string; effortPinnedByUser?: boolean };
const EFFORT_CONFIG_ID = "effort";
function toSdkEffortLevel(value: string | undefined): string | null {
  return value === undefined || value === "default" ? null : value;
}

export async function createSession(q: Query, levels: string[], seed?: string) {
    const modes = levels;
    const fastMode = undefined;
    const configOptions = buildConfigOptions(
      modes,
      seed,
      fastMode,
    );
    // Seed the context window WITHOUT any extra IPC on the session/new path.
    return { query: q, configOptions, modes } as Session;
}

export async function pick(session: Session, configId: string, value: string) {
      session.configOptions = session.configOptions.map((o) =>
        o.id === configId && typeof o.currentValue === "string" ? { ...o, currentValue: value } : o,
      );
      if (configId === EFFORT_CONFIG_ID) {
        await session.query.applyFlagSettings({
          effortLevel: toSdkEffortLevel(value),
        });
        session.effortPinnedByUser = value !== "default";
      }
}

export async function switchModel(session: Session, levels: string[]) {
      const currentEffort = session.configOptions.find((o) => o.id === EFFORT_CONFIG_ID)?.currentValue;
      session.modes = levels;
      session.configOptions = buildConfigOptions(
        session.modes,
        currentEffort,
        {
          disabledReason: session.fastModeDisabledReason,
        },
      );
      if (session.effortPinnedByUser) {
        const newEffort = session.configOptions.find((o) => o.id === EFFORT_CONFIG_ID)?.currentValue;
        if (newEffort !== currentEffort) {
          await session.query.applyFlagSettings({
            effortLevel: toSdkEffortLevel(newEffort),
          });
        }
      }
}

export function buildConfigOptions(levels: string[], current?: string, _fast?: unknown): Option[] {
  const options = [{ value: "default", name: "Default" }, ...levels.map((l) => ({ value: l, name: l }))];
  const valid = current && options.some((o) => o.value === current) ? current : "default";
  return [{ id: EFFORT_CONFIG_ID, currentValue: valid, options }];
}
`;

type Option = { id: string; currentValue: string; options: Array<{ value: string; name: string; description?: string }> };
type Flags = { effortLevel?: string | null; ultracode?: boolean };
type Applied = { ultracode?: boolean; ultracodeAvailable?: boolean };
type Query = { applyFlagSettings(flags: Flags): Promise<void>; getSettings(): Promise<{ applied: Applied }> };
type Session = { query: Query; configOptions: Option[]; modes: string[]; effortPinnedByUser?: boolean };
type Patched = {
  createSession(q: Query, levels: string[], seed?: string): Promise<Session>;
  pick(session: Session, configId: string, value: string): Promise<void>;
  switchModel(session: Session, levels: string[]): Promise<void>;
};

function load(): Patched {
  const compiled = ts.transpileModule(patchUltracode(upstream), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports = {} as Patched;
  new Function('exports', compiled)(exports);
  return exports;
}

/** A CLI that answers `get_settings` from the answers given, in order, and
 *  records every flag change it is sent. */
function cli(answers: Array<Applied | Error>) {
  const flags: Flags[] = [];
  const query: Query = {
    applyFlagSettings: async (sent) => { flags.push(sent); },
    getSettings: async () => {
      const answer = answers.length > 1 ? answers.shift()! : answers[0];
      if (answer instanceof Error) throw answer;
      return { applied: answer };
    },
  };
  return { query, flags };
}

const LEVELS = ['low', 'medium', 'high', 'xhigh', 'max'];
const effort = (session: Session) => session.configOptions.find((o) => o.id === 'effort')!;

describe('the Claude adapter offers Ultracode as an effort', () => {
  it('lists Ultracode after the levels when the CLI says this model can run it', async () => {
    const agent = load();
    const chat = await agent.createSession(cli([{ ultracode: false, ultracodeAvailable: true }]).query, LEVELS);
    const values = effort(chat).options.map((o) => o.value);
    expect(values).toEqual(['default', ...LEVELS, 'ultracode']);
    expect(effort(chat).options.at(-1)!.name).toBe('Ultracode');
    expect(effort(chat).currentValue).toBe('default');
  });

  it('leaves Ultracode out when the CLI says it is not available, or cannot answer', async () => {
    const agent = load();
    const unavailable = await agent.createSession(cli([{ ultracode: false, ultracodeAvailable: false }]).query, LEVELS);
    const silent = await agent.createSession(cli([new Error('closed')]).query, LEVELS);
    expect(effort(unavailable).options.map((o) => o.value)).not.toContain('ultracode');
    expect(effort(silent).options.map((o) => o.value)).not.toContain('ultracode');
  });

  it('shows Ultracode as the current effort while the CLI has it on', async () => {
    const agent = load();
    const chat = await agent.createSession(cli([{ ultracode: true, ultracodeAvailable: true }]).query, LEVELS, 'xhigh');
    expect(effort(chat).currentValue).toBe('ultracode');
  });

  it('turns Ultracode on when picked, and off when any other level is picked', async () => {
    const agent = load();
    const claude = cli([{ ultracode: false, ultracodeAvailable: true }]);
    const chat = await agent.createSession(claude.query, LEVELS);
    await agent.pick(chat, 'effort', 'ultracode');
    await agent.pick(chat, 'effort', 'xhigh');
    await agent.pick(chat, 'effort', 'default');
    expect(claude.flags).toEqual([
      { effortLevel: 'ultracode' },
      { effortLevel: 'xhigh', ultracode: false },
      { effortLevel: null, ultracode: false },
    ]);
    expect(effort(chat).currentValue).toBe('default');
  });

  it('asks the CLI again after a model switch and turns Ultracode off when the new model cannot run it', async () => {
    const agent = load();
    const claude = cli([
      { ultracode: false, ultracodeAvailable: true },
      { ultracode: false, ultracodeAvailable: false },
    ]);
    const chat = await agent.createSession(claude.query, LEVELS);
    await agent.pick(chat, 'effort', 'ultracode');
    await agent.switchModel(chat, ['low', 'medium', 'high', 'max']);
    expect(effort(chat).options.map((o) => o.value)).not.toContain('ultracode');
    expect(effort(chat).currentValue).toBe('default');
    expect(claude.flags.at(-1)).toEqual({ effortLevel: null, ultracode: false });
  });

  it('keeps Ultracode across a switch to another model that can run it', async () => {
    const agent = load();
    const claude = cli([
      { ultracode: false, ultracodeAvailable: true },
      { ultracode: true, ultracodeAvailable: true },
    ]);
    const chat = await agent.createSession(claude.query, LEVELS);
    await agent.pick(chat, 'effort', 'ultracode');
    await agent.switchModel(chat, LEVELS);
    expect(effort(chat).currentValue).toBe('ultracode');
    expect(claude.flags).toEqual([{ effortLevel: 'ultracode' }]);
  });

  it('refuses to patch an adapter whose shapes moved', () => {
    expect(() => patchUltracode(upstream.replace('effortLevel: toSdkEffortLevel(value),', 'effortLevel: value,')))
      .toThrow(/audit the ultracode patch/);
  });
});
