import { readFileSync } from 'node:fs';
import { join } from 'node:path';

export default {
  verify(source) {
    const lock = readFileSync(join(source, 'Cargo.lock'), 'utf8');
    if (!/name = "agent-client-protocol"\nversion = "1\.0\.0"/.test(lock)) {
      throw new Error('Goose ACP wire dependency changed; audit the Rust connector before release');
    }
  },
  cargo: { package: 'goose-cli', bin: 'goose' },
  manifest: { adapter: 'goose' },
};
