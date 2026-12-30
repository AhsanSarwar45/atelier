// What a message holds, from Atelier to DeepSeek Harness and back.

import { readsImages } from './models.mjs';
import { INVALID, Refused } from './rpc.mjs';

const IMAGES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif'];

const file = (link) => `\n[file ${[link.name, link.uri].filter(Boolean).join(': ')}]\n`;

/** Two texts in a row are two things that were said, such as the user's words and a note of Atelier's. */
const APART = '\n\n';

/** The message as text alone, which is where a command stands. */
export const spoken = (blocks) =>
  blocks
    .filter((block) => block.type === 'text')
    .map((block) => block.text)
    .join(APART);

/** The blocks of a prompt as dsh takes them, with its images kept. */
export async function heard(ctx, choice, blocks) {
  const images = blocks.filter((block) => block.type === 'image');
  if (images.length && !(await readsImages(ctx, choice))) {
    throw new Refused(INVALID, `${choice.model} cannot read images. Choose another model to send them.`);
  }
  if (images.some((image) => !IMAGES.includes(image.mimeType))) {
    throw new Refused(INVALID, 'DeepSeek reads PNG, JPEG, WebP and GIF images.');
  }
  const saved = images.length
    ? await ctx.get('attachments').saveImages(
        images.map(({ data, mimeType }) => ({ data: Buffer.from(data, 'base64'), mediaType: mimeType }))
      )
    : [];
  const content = [];
  const say = (text) => {
    const last = content.at(-1);
    if (last?.type === 'text') last.text += text;
    else if (text) content.push({ type: 'text', text });
  };
  for (const [place, block] of blocks.entries()) {
    if (block.type === 'text') say(blocks[place - 1]?.type === 'text' ? APART + block.text : block.text);
    else if (block.type === 'image') content.push({ type: 'image', attachment: saved.shift() });
    else if (block.type === 'resource_link') say(file(block));
    else if (block.type === 'resource') {
      const { uri, text } = block.resource;
      say(text === undefined ? file({ uri }) : `\n<file path="${uri}">\n${text}\n</file>\n`);
    }
  }
  if (!content.length) throw new Refused(INVALID, 'The message is empty.');
  return content;
}

/** A result's blocks as the protocol shows them. */
export async function shown(ctx, blocks) {
  const content = [];
  for (const block of blocks ?? []) {
    if (block.type === 'text' && block.text) {
      content.push({ type: 'content', content: { type: 'text', text: block.text } });
    } else if (block.type === 'image') {
      const { data, ref } = await ctx.get('attachments').readImage(block.attachment);
      content.push({
        type: 'content',
        content: { type: 'image', data: Buffer.from(data).toString('base64'), mimeType: ref.mediaType },
      });
    }
  }
  return content;
}
