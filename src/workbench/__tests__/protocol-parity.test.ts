import fs from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { _WIRE_PARITY } from '@/workbench/protocol';
import {
  WIRE_COMMAND_TYPES,
  WIRE_EVENT_TYPES,
  WIRE_WATCH_FRAME_KINDS,
} from '@/workbench/protocol-wire.generated';

const fixturePath = path.resolve(
  process.cwd(),
  'server/tests/fixtures/workbench-contract.json',
);

describe('Rust <-> TypeScript wire protocol parity', () => {
  it('enforces exact compile-time union parity with protocol-wire.generated.ts', () => {
    expect(_WIRE_PARITY).toEqual({
      commands: true,
      events: true,
      watchFrames: true,
    });
  });

  it('covers every command, event, and watchFrame in workbench-contract.json', () => {
    const fixture = JSON.parse(fs.readFileSync(fixturePath, 'utf8')) as {
      commands: Array<{ type: string }>;
      events: Array<{ type: string }>;
      watchFrames: Array<{ kind: string }>;
    };

    const commands = new Set<string>(WIRE_COMMAND_TYPES);
    const events = new Set<string>(WIRE_EVENT_TYPES);
    const watchFrames = new Set<string>(WIRE_WATCH_FRAME_KINDS);

    for (const command of fixture.commands) {
      expect(commands.has(command.type), `missing command ${command.type}`).toBe(true);
    }
    for (const event of fixture.events) {
      expect(events.has(event.type), `missing event ${event.type}`).toBe(true);
    }
    for (const frame of fixture.watchFrames) {
      expect(watchFrames.has(frame.kind), `missing watchFrame ${frame.kind}`).toBe(true);
    }
  });
});
