/**
 * The HTML a Markdown document may carry, and what of it is drawn.
 *
 * GitHub's rules: a fixed list of elements and attributes, no scripts, no
 * styles, no event handlers and only web addresses. `rehype-sanitize` ships
 * that list; this adds what its default leaves readable.
 */
import { defaultSchema, type Options as Schema } from 'rehype-sanitize';

interface Node {
  type: string;
  tagName?: string;
  value?: string;
  children?: Node[];
}

export const DOCUMENT_SCHEMA: Schema = {
  ...defaultSchema,
  // Removed with everything inside them. An element that is only not on the
  // list keeps its text, and the text of these is code, not words.
  strip: ['script', 'style', 'svg', 'iframe', 'noscript', 'template', 'textarea', 'title'],
};

const TAG = /<(?=\/?([a-z][a-z0-9-]*))/gi;

/** `<name>` or `<plugin-name>`: written like a tag, but no HTML element. */
function isPlaceholder(tag: string): boolean {
  return tag.includes('-') || document.createElement(tag) instanceof HTMLUnknownElement;
}

function escapePlaceholders(node: Node): void {
  // An SVG drawing is made of elements HTML does not know, and is removed whole.
  if (node.type === 'raw' && node.value && !/<svg\b/i.test(node.value)) {
    node.value = node.value.replace(TAG, (bracket, tag: string) => (isPlaceholder(tag) ? '&lt;' : bracket));
  }
  node.children?.forEach(escapePlaceholders);
}

/** Keeps placeholders such as `<name>` as text; parsed as HTML they would vanish. */
export function rehypePlaceholders() {
  return (tree: unknown) => escapePlaceholders(tree as Node);
}

/** Whether an element of the parsed document has an image anywhere in it. */
export function hasImage(node: unknown): boolean {
  const { tagName, children } = (node ?? {}) as Partial<Node>;
  return tagName === 'img' || (children ?? []).some(hasImage);
}
