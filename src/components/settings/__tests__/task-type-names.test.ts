import { expect, it } from 'vitest';

import { taskTypeName } from '@/components/settings/task-type-names';

it('writes a task type as a name', () => {
  expect(['ui_change', 'bug', 'qa', 'api_change', 'data-fix'].map(taskTypeName)).toEqual(['UI change', 'Bug', 'QA', 'API change', 'Data fix']);
});
