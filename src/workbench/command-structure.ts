/** Here-documents of a shell command: which part of its text is a command and which is data. */

interface MaskedShell {
  visible: string;
  heredocs: number;
  documents: HereDocument[];
}

export interface HereDocument {
  body: string;
  delimiter: string;
}

export function hereDocumentOpeners(text: string): Array<{ delimiter: string; stripTabs: boolean }> {
  const found: Array<{ delimiter: string; stripTabs: boolean }> = [];
  const pattern = /(?<!<)<<(-)?(?!<)\s*(?:(['"])([^'"\r\n]+)\2|\\?([^\s;&|<>]+))/g;
  for (const match of text.matchAll(pattern)) {
    const delimiter = match[3] ?? match[4] ?? '';
    if (delimiter) found.push({ delimiter, stripTabs: match[1] === '-' });
  }
  return found;
}

/** Hide here-document bodies while retaining the command that consumes each
 * body and every command before and after it. A body is data/code belonging to
 * that one launcher; it is not top-level shell syntax. */
export function maskHereDocuments(command: string): MaskedShell {
  const lines = command.split(/(?<=\n)/);
  const pending: Array<{ delimiter: string; stripTabs: boolean }> = [];
  let active: { delimiter: string; stripTabs: boolean } | undefined;
  let visible = '';
  let heredocs = 0;
  const documents: HereDocument[] = [];
  let body: string[] = [];

  for (const line of lines) {
    const withoutNewline = line.replace(/\r?\n$/, '');
    if (active) {
      const candidate = active.stripTabs ? withoutNewline.replace(/^\t+/, '') : withoutNewline;
      visible += line.endsWith('\n') ? '\n' : '';
      if (candidate === active.delimiter) {
        documents.push({ body: body.join(''), delimiter: active.delimiter });
        body = [];
        active = pending.shift();
      } else body.push(line);
      continue;
    }

    visible += line;
    for (const opener of hereDocumentOpeners(line)) {
      pending.push(opener);
      heredocs += 1;
    }
    active = pending.shift();
  }
  // A truncated stored call can end before its delimiter. Its body still
  // belongs to the launcher and must not leak back into top-level shell text.
  if (active) documents.push({ body: body.join(''), delimiter: active.delimiter });
  return { visible, heredocs, documents };
}
