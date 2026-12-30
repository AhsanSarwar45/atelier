// Run after the web build. The gallery is served only as an Atelier composition.
import { readFile, readdir, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { build, transform } from 'esbuild';

const here = dirname(fileURLToPath(import.meta.url));
const cssDir = join(here, '../../../out/_next/static/css');
const styles = await Promise.all(
  (await readdir(cssDir)).filter((n) => n.endsWith('.css')).map((n) => readFile(join(cssDir, n), 'utf8')),
);
const theme = styles.find((s) => s.includes('--surface-base:') && s.includes('--background:'));
if (!theme) throw new Error('Build the app first.');
const css = await transform(
  theme.replace(/@font-face\{[^}]*\}/g, '').replace(/url\([^)]*\)/g, 'none') +
    (await readFile(join(here, 'gallery.css'), 'utf8')),
  { loader: 'css', minify: true },
);
const result = await build({
  entryPoints: [join(here, 'gallery.tsx')],
  format: 'iife',
  bundle: true,
  platform: 'browser',
  write: false,
  target: ['chrome110'],
  minify: true,
  jsx: 'automatic',
  define: { 'process.env.NODE_ENV': '"production"' },
});
const js = result.outputFiles[0].text.replace(/<\/script/gi, '<\\/script');
const html = `<style>${css.code}</style><div class="dark" id="root"></div><script>${js}</script>`;
const artifact = JSON.stringify({
  version: 1,
  kind: 'composition',
  title: 'Atelier · 42 interaction previews',
  width: 740,
  height: 516,
  html,
});
if (Buffer.byteLength(artifact) > 8 * 1024 * 1024) throw new Error('Composition exceeds 8 MiB.');
await writeFile(process.argv[2], artifact);
