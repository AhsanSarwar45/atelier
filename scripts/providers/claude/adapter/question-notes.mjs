// Pass on the note a user adds to an answer.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export function patchQuestionNotes(source) {
  const file = join(source, 'src', 'elicitation.ts');
  let code = readFileSync(file, 'utf8');
  const answers = `  const answers: AskUserQuestionOutput["answers"] = {};
  questions.forEach((question, index) => {`;
  if (code.split(answers).length - 1 !== 1) {
    throw new Error('claude-acp question response shape changed; audit native note parity');
  }
  code = code.replace(answers, `  const answers: AskUserQuestionOutput["answers"] = {};
  const annotations: Record<string, { notes: string }> = {};
  questions.forEach((question, index) => {
    const note = content[\`__atelier_note_\${questionFieldKey(index)}\`];
    if (typeof note === "string" && note.trim() !== "") {
      annotations[question.question] = { notes: note.trim() };
    }`);
  const result = `  return { action: "answered", updatedInput: { ...toolInput, answers } };`;
  if (code.split(result).length - 1 !== 1) {
    throw new Error('claude-acp AskUserQuestion result changed; audit native note parity');
  }
  code = code.replace(result, `  return {
    action: "answered",
    updatedInput: {
      ...toolInput,
      answers,
      ...(Object.keys(annotations).length > 0 ? { annotations } : {}),
    },
  };`);
  writeFileSync(file, code);
}
