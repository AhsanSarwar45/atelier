/**
 * What an automated message shows the person when unfolded: the text the
 * agent was given, without what only the agent needs. Atelier block tags
 * (`<atelier_chat_message>`), the label line the row already shows, and a
 * chat message's header and reply command are left out; the sender and
 * message IDs from that header come back as fields to draw on their own.
 */
export interface AutomatedBody {
  text: string;
  /** The chat a chat message came from. */
  sender?: string;
  messageId?: string;
  replyTo?: string;
}

const TAG = /<\/?atelier_[a-z_]+(?:\s[^>]*)?>/g;
// Written by `send` in server/src/routes/workbench/team.rs.
const CHAT_HEADER = /^From chat ".*" \(([^)\s]+)\), message (m-[0-9a-f]+)(?:, replying to (\S+))?:$/;
const REPLY_LINE = /^Reply with: atelier tool chat send /;

export function automatedBody(full: string, label: string): AutomatedBody {
  const body: AutomatedBody = { text: '' };
  const lines = full.replace(TAG, '').split('\n');
  if (lines[0]?.trim() === label.trim()) lines.shift();
  const kept: string[] = [];
  for (const line of lines) {
    const header = body.messageId ? null : CHAT_HEADER.exec(line.trim());
    if (header) {
      [, body.sender, body.messageId, body.replyTo] = header;
      continue;
    }
    if (body.messageId && REPLY_LINE.test(line.trim())) continue;
    kept.push(line);
  }
  body.text = kept.join('\n').replace(/\n{3,}/g, '\n\n').trim();
  return body;
}
