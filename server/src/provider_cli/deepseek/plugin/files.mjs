// The files the agent creates.

import { constants, open } from 'node:fs/promises';

/**
 * dsh makes a new file readable by the user alone. This gives it the access
 * any other new file gets, and the version dsh knows the file by after that.
 */
export function usualAccess(files) {
  const write = files.writeText.bind(files);
  files.writeText = async (target, ...rest) => {
    const written = await write(target, ...rest);
    if (written.operation !== 'create') return written;
    try {
      const file = await open(files.processPath(target), constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
      try {
        await file.chmod(0o666 & ~process.umask());
      } finally {
        await file.close();
      }
      return { ...written, version: (await files.stat(target)).version };
    } catch {
      return written;
    }
  };
}
