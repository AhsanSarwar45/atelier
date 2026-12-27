// Pass on the note a user adds to an answer.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchQuestionNotes(source) {
  const file = join(source, 'src', 'CodexElicitationHandler.ts');
  let code = readFileSync(file, 'utf8');
  const answer = `            answers[question.id] = {
                answers: Array.isArray(value)
                    ? value.map(String)
                    : [String(value)],
            };`;
  if (code.split(answer).length - 1 !== 1) {
    throw new Error('codex-acp request_user_input response changed; audit native note parity');
  }
  code = code.replace(answer, `            const selectedAnswers = Array.isArray(value)
                ? value.map(String)
                : [String(value)];
            const note = content[\`__atelier_note_\${question.id}\`];
            if (typeof note === "string" && note.trim() !== "") {
                selectedAnswers.push(\`Additional note: \${note.trim()}\`);
            }
            answers[question.id] = { answers: selectedAnswers };`);
  writeFileSync(file, code);
}
