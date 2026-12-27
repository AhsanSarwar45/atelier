/** The part of Node 22's own SQLite that the tests use; the installed Node types are older. */
declare module 'node:sqlite' {
  type Value = string | number | null;
  export class DatabaseSync {
    constructor(path: string);
    exec(sql: string): void;
    prepare(sql: string): { run(...values: Value[]): unknown };
    close(): void;
  }
}
