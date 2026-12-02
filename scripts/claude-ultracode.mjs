// Offer Ultracode as an effort, on the models Claude Code says can run it.
//
// Upstream's Effort option lists the model's `supportedEffortLevels`, and the
// SDK types those as low..max. Ultracode is not one of them: Claude Code keeps
// it as a session switch beside the level (xhigh plus standing workflows),
// set through `apply_flag_settings` with `effortLevel: "ultracode"` and
// cleared with `ultracode: false`. Its own effort slider shows it as the step
// past the levels, so the menu does too. Whether this session can run it, and
// whether it is on, are asked of the CLI (`get_settings` answers
// `applied.ultracodeAvailable` and `applied.ultracode`), so no model list lives
// here: a model the CLI does not allow simply gets no row. Measured 2026-11-25
// against CLI 2.1.306: `get_settings` answers before a fresh session's first
// turn, and picking xhigh after ultracode leaves ultracode on unless
// `ultracode: false` is sent with it.
export function patchClaudeUltracode(source) {
  const functionsAnchor = 'export function buildConfigOptions(';
  const createOpen = '    const configOptions = buildConfigOptions(\n      modes,\n';
  const createClose = '      fastMode,\n    );\n    // Seed the context window WITHOUT';
  const pick = '        await session.query.applyFlagSettings({\n          effortLevel: toSdkEffortLevel(value),\n        });';
  const switchOpen = '      session.configOptions = buildConfigOptions(\n        session.modes,\n';
  const switchClose = '          disabledReason: session.fastModeDisabledReason,\n        },\n      );\n';
  const clamp = '          await session.query.applyFlagSettings({\n            effortLevel: toSdkEffortLevel(newEffort),\n          });';
  for (const anchor of [functionsAnchor, createOpen, createClose, pick, switchOpen, switchClose, clamp]) {
    if (source.split(anchor).length !== 2) {
      throw new Error('Claude effort anchors changed; audit the ultracode patch');
    }
  }
  const functions = `/** Whether this session can run Ultracode, and whether it is on (Atelier). */
type AtelierUltracode = { available: boolean; active: boolean };

/** Asks the CLI; a CLI that cannot say within 3s gets no Ultracode row. */
async function atelierAskUltracode(query: unknown): Promise<AtelierUltracode> {
  const ask = (query as { getSettings?: () => Promise<unknown> }).getSettings;
  if (typeof ask !== "function") return { available: false, active: false };
  const answer = await Promise.race([
    ask.call(query).then(
      (settings) => settings as { applied?: { ultracode?: unknown; ultracodeAvailable?: unknown } } | null,
      () => null,
    ),
    new Promise<null>((resolve) => setTimeout(() => resolve(null), 3000)),
  ]);
  const available = answer?.applied?.ultracodeAvailable === true;
  return { available, active: available && answer?.applied?.ultracode === true };
}

/** The Effort option with Ultracode after the levels, current while it is on. */
function atelierWithUltracode<T>(state: AtelierUltracode, configOptions: T[]): T[] {
  if (!state.available) return configOptions;
  return configOptions.map((entry) => {
    const option = entry as unknown as { id: string; currentValue?: unknown; options?: Array<{ value?: unknown }> };
    if (option.id !== EFFORT_CONFIG_ID || !Array.isArray(option.options)) return entry;
    const offered = option.options.some((choice) => choice.value === "ultracode");
    return {
      ...option,
      options: offered
        ? option.options
        : [...option.options, { value: "ultracode", name: "Ultracode", description: "Extra high effort, with workflows" }],
      currentValue: state.active ? "ultracode" : option.currentValue,
    } as unknown as T;
  });
}

/** The flags for an effort pick: Ultracode turns the switch on; any other
 *  level, Default included, turns it off, or a pick of xhigh would leave it on. */
function atelierEffortFlags(value: string | undefined): Parameters<Query["applyFlagSettings"]>[0] {
  return (value === "ultracode"
    ? { effortLevel: "ultracode" }
    : { effortLevel: toSdkEffortLevel(value), ultracode: false }) as unknown as Parameters<Query["applyFlagSettings"]>[0];
}

${functionsAnchor}`;
  return source
    .replace(functionsAnchor, functions)
    .replace(createOpen, createOpen.replace('buildConfigOptions(', 'atelierWithUltracode(await atelierAskUltracode(q), buildConfigOptions('))
    .replace(createClose, createClose.replace('    );', '    ));'))
    .replace(pick, '        await session.query.applyFlagSettings(atelierEffortFlags(value));')
    .replace(switchOpen, switchOpen.replace('buildConfigOptions(', 'atelierWithUltracode(await atelierAskUltracode(session.query), buildConfigOptions('))
    .replace(switchClose, switchClose.replace('      );', '      ));'))
    .replace(clamp, '          await session.query.applyFlagSettings(atelierEffortFlags(newEffort));');
}
