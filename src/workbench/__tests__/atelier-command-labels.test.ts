/**
 * Every `atelier` command reads in the chat as what it did.
 *
 * The list of commands is the program's own (`atelier commands --json`,
 * generated into atelier-commands.generated.ts), so a command added to the
 * program without a label fails here rather than drawing as raw shell.
 */
import { describe, expect, it } from 'vitest';

import { ATELIER_COMMANDS } from '@/workbench/atelier-commands.generated';
import { RAN_KINDS, whatACommandDid, whatItRan } from '@/workbench/tool-call-summary';

describe('every atelier command has a label', () => {
  it.each(ATELIER_COMMANDS.map((command) => [command.path, command] as const))('atelier %s', (_path, command) => {
    const ran = whatACommandDid(command.example);
    expect(ran, command.example).not.toBeNull();
    expect(ran!.said).not.toMatch(/^atelier\b/);
    expect(RAN_KINDS).toContain(ran!.kind);
    expect(ran!.grave).toBe(command.effect === 'delete');
    expect(whatItRan('Bash', { command: command.example })?.said).toBe(ran!.said);
  });

  it('labels the same command the same way through the tool prefix', () => {
    expect(whatACommandDid('atelier tool task show 12')?.said).toBe(whatACommandDid('atelier task show 12')?.said);
    expect(whatACommandDid('atelier tool workflow list')?.said).toBe(whatACommandDid('atelier workflow list')?.said);
  });
});

describe('labels name what the command acted on', () => {
  it.each([
    ['atelier task show 12', 'Read task #12'],
    ['atelier task start 12', 'Started task #12'],
    ['atelier task check 12 export', 'Checked export on task #12'],
    ['atelier task list', 'Listed tasks'],
    ['atelier grid prove login mobile proof', 'Proved mobile × proof in grid login'],
    ['atelier grid next login', 'Read the next cells of grid login'],
    ['atelier tool memory add port --scope project', 'Saved memory port'],
    ['atelier tool memory remove port', 'Removed memory port'],
    ['atelier tool memory show port', 'Read memory port'],
    ['atelier workflow list', 'Listed workflows'],
    ['atelier workflow show review', 'Read workflow review'],
    ['atelier workflow save < review.json', 'Saved a workflow'],
    ['atelier workflow delete review', 'Deleted workflow review'],
    ['atelier workflow done pass', 'Finished the stage: pass'],
    ['atelier chat rename chat-1 Login fix', 'Renamed chat chat-1'],
    ['atelier worktree delete ../repo-job', 'Deleted worktree ../repo-job'],
    ['atelier library show deploy-notes', 'Read library item deploy-notes'],
    ['atelier settings get search', 'Read the search settings'],
    ['atelier tool chrome up', 'Started Chrome'],
    ['atelier tool screen-check capture --url http://localhost:3000', 'Captured a screen check'],
  ])('%s', (command, said) => {
    expect(whatACommandDid(command)?.said).toBe(said);
  });
});

describe('no label for a command the program does not have', () => {
  it.each(['atelier tool checks', 'atelier project mode', 'atelier task frobnicate', 'atelier tool unknown'])('%s', (command) => {
    expect(whatACommandDid(command)).toBeNull();
  });
});
