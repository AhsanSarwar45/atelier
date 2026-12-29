/**
 * HTML inside a Markdown document. A README may mix HTML with its Markdown,
 * the way GitHub allows: a centred logo, a row of badges, a collapsed section.
 * A plugin's page, an MCP server's page and the Files tab draw it as GitHub
 * does. Scripts and event handlers in it never reach the page. A chat message
 * is not a document: a tag typed there stays the text that was typed.
 */
import { cleanup, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { MarkdownBody } from '@/components/markdown-body';
import { ItemPage } from '@/components/settings/item-page';
import { MarkdownPane } from '@/workbench/file-preview';

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }), usePathname: () => '/', useSearchParams: () => new URLSearchParams() }));

afterEach(cleanup);

const README = `<p align="center">
  <img src="https://example.test/logo.svg" alt="Acme" width="320">
</p>

<h1 align="center">Acme MCP Server</h1>

<!-- Line 1: project -->
<p align="center">
  <a href="https://github.com/acme/server"><img src="https://img.example.test/official.svg" alt="Official server"></a>
  <a href="https://github.com/acme/server/stargazers"><img src="https://img.example.test/stars.svg" alt="Stars"></a>
</p>

The **official** server, see [the docs](https://example.test/docs).
`;

function readmeOf(readme: string): HTMLElement {
  render(<ItemPage kind="plugin" title="Acme" facts={[]} testId="plugin-page" readme={readme} />);
  return screen.getByTestId('plugin-page-readme');
}

it('a plugin README draws its HTML as elements', () => {
  const page = readmeOf(README);
  expect(page.textContent).not.toMatch(/<\/?(p|h1|a|img)\b|<!--/);
  expect(within(page).getByRole('heading', { level: 1, name: 'Acme MCP Server' }).getAttribute('align')).toBe('center');
  expect(within(page).getByAltText('Acme').getAttribute('width')).toBe('320');
  expect(within(page).getByText('official').tagName).toBe('STRONG');
});

it('a linked image in a README is the image itself, not a badge around it', () => {
  const page = readmeOf(README);
  const link = within(page).getByAltText('Official server').closest('a');
  expect(link?.getAttribute('href')).toBe('https://github.com/acme/server');
  expect(link?.getAttribute('target')).toBe('_blank');
  expect(link?.getAttribute('data-testid')).not.toBe('markdown-web-badge');
});

it('a collapsed section keeps the Markdown between its tags', () => {
  const page = readmeOf('<details>\n<summary>Setup</summary>\n\nRun **this** first.\n\n- one\n- two\n\n</details>\n\nAfter.');
  const section = page.querySelector('details');
  expect(section, 'the README has a details element').not.toBeNull();
  expect(section?.querySelector('summary')?.textContent).toBe('Setup');
  expect(section?.querySelector('strong')?.textContent).toBe('this');
  expect(section?.querySelectorAll('li')).toHaveLength(2);
  expect(section?.textContent).not.toContain('After.');
});

it('scripts, handlers and unsafe addresses in a README never reach the page', () => {
  const page = readmeOf(
    '<b onclick="steal()">Bold</b>\n\n<script>steal()</script>\n\n<iframe src="https://evil.test"></iframe>\n\n<a href="javascript:steal()">Go</a>\n\n<div style="position:fixed;inset:0">Over</div>',
  );
  expect(within(page).getByText('Bold').tagName).toBe('B');
  expect(within(page).getByText('Bold').hasAttribute('onclick')).toBe(false);
  expect(page.querySelector('script, iframe')).toBeNull();
  expect(page.textContent).not.toContain('steal');
  expect(within(page).getByText('Go').closest('a')?.getAttribute('href') ?? '').not.toContain('javascript');
  expect(within(page).getByText('Over').getAttribute('style') ?? '').not.toContain('fixed');
});

it('a placeholder such as <name> in a README stays readable', () => {
  const page = readmeOf('<b>Usage</b>: run acme <name> to start.');
  expect(within(page).getByText('Usage').tagName).toBe('B');
  expect(page.textContent).toContain('run acme <name> to start.');
});

it('a link whose words are formatted keeps its words', () => {
  const page = readmeOf('<a href="https://support.example.test/start"><b>Getting started</b></a>');
  expect(within(page).getByText('Getting started').closest('a')?.getAttribute('href')).toBe('https://support.example.test/start');
  expect(page.textContent).not.toContain('support.example.test');
});

it('an image keeps the height it was given, and a style sheet or drawing leaves no text behind', () => {
  const page = readmeOf('<img src="https://example.test/a.png" alt="Small" height="40">\n\n<style>p { color: red }</style>\n\n<svg viewBox="0 0 1 1"><text>drawn</text></svg>\n\nWords.');
  expect(within(page).getByAltText('Small').style.height).toBe('40px');
  expect(page.textContent?.trim()).toBe('Words.');
});

it('a file with images for light and dark themes loads both from its own folder', () => {
  render(
    <MarkdownPane
      path="/home/me/acme/README.md"
      text={'<picture>\n<source media="(prefers-color-scheme: dark)" srcset="./dark.png 1x, https://example.test/dark.png 2x">\n<img src="light.png" alt="Logo">\n</picture>'}
    />,
  );
  const file = screen.getByTestId('file-preview-markdown');
  const media = (name: string) => `/api/fs/media?path=${encodeURIComponent(`/home/me/acme/${name}`)}`;
  expect(file.querySelector('source')?.getAttribute('srcset')).toBe(`${media('dark.png')} 1x, https://example.test/dark.png 2x`);
  expect(within(file).getByAltText('Logo').getAttribute('src')).toBe(media('light.png'));
});

it('a Markdown file in the Files tab draws its HTML as elements', () => {
  render(<MarkdownPane path="/home/me/acme/README.md" text={README} />);
  const file = screen.getByTestId('file-preview-markdown');
  expect(file.textContent).not.toMatch(/<\/?(p|h1|a|img)\b|<!--/);
  expect(within(file).getByRole('heading', { level: 1, name: 'Acme MCP Server' })).toBeTruthy();
});

it('a tag typed in a chat message stays text', () => {
  const { container } = render(<MarkdownBody>{'Use <b>bold</b> or <slug> here.'}</MarkdownBody>);
  expect(container.textContent).toContain('Use <b>bold</b> or <slug> here.');
  expect(container.querySelector('b')).toBeNull();
});
