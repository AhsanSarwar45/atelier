import { readFileSync } from 'node:fs';

import { cleanup, render, screen } from '@testing-library/react';
import postcss from 'postcss';
import tailwind from 'tailwindcss';
import { beforeAll, expect, it } from 'vitest';

import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';

import config from '../../../../tailwind.config';

let sheet: HTMLElement;
let popover: HTMLElement;
let css: postcss.Root;

beforeAll(async () => {
  render(<Dialog defaultOpen>
    <DialogContent shape="sheet" aria-describedby={undefined}><DialogTitle>Add Project</DialogTitle></DialogContent>
  </Dialog>);
  sheet = screen.getByRole('dialog').cloneNode(false) as HTMLElement;
  cleanup();
  render(<Popover defaultOpen>
    <PopoverTrigger>New task</PopoverTrigger>
    <PopoverContent>Start a task</PopoverContent>
  </Popover>);
  popover = screen.getByRole('dialog').cloneNode(false) as HTMLElement;
  cleanup();
  const content = [{ raw: [sheet.className, popover.className].join(' ') }];
  const source = readFileSync('src/app/globals.css', 'utf8');
  css = (await postcss([tailwind({ ...config, content })]).process(source, { from: undefined })).root;
});

// jsdom matches selectors but does not evaluate media queries. Apply the
// emitted animation declarations for a 390 px phone in stylesheet order.
function phoneMotion(element: HTMLElement, state: 'open' | 'closed', reduced = false) {
  element.dataset.state = state;
  const phase = state === 'open' ? 'enter' : 'exit';
  let animation = 'none';
  let important = false;
  let offset = '0';
  const rules = css.clone();
  rules.walkAtRules('media', media => {
    const query = media.params;
    if (query.includes('prefers-reduced-motion') && query.includes('no-preference') === reduced) media.remove();
    else if (query.startsWith('(min-width:')) media.remove();
  });
  rules.walkDecls(/^animation(-name)?$|^--tw-(enter|exit)-translate-y$/, declaration => {
    const rule = declaration.parent;
    if (rule?.type !== 'rule' || !element.matches(rule.selector)) return;
    if (declaration.prop === '--tw-' + phase + '-translate-y') offset = declaration.value;
    // Tailwind emits state variants last. An earlier !important declaration
    // still wins over a normal declaration in those variants.
    if (declaration.prop.startsWith('animation') && (!important || declaration.important)) {
      animation = declaration.value;
      important = Boolean(declaration.important);
    }
  });
  return { animation, offset };
}

it.each(['open', 'closed'] as const)('keeps the phone sheet at or below its resting position when %s', state => {
  const { animation, offset } = phoneMotion(sheet, state);
  expect(animation).toBe(state === 'open' ? 'enter' : 'exit');
  expect(offset, 'phone sheet travels above its resting position').not.toMatch(/^-/);
});

it.each(['sheet', 'popover'])('disables the %s animation with reduced motion', name => {
  const element = name === 'sheet' ? sheet : popover;
  expect(phoneMotion(element, 'open').animation).toBe('enter');
  expect(phoneMotion(element, 'open', true).animation, 'reduced motion still animates ' + name).toBe('none');
  expect(phoneMotion(element, 'closed', true).animation, 'reduced motion still animates ' + name).toBe('none');
});
