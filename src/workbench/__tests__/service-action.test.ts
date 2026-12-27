import { describe, expect, it } from 'vitest';

import { normalizeServiceAction } from '@/workbench/service-action';

/** `server/method`, as an adapter sends the two halves of a call. */
const call = (name: string) => {
  const at = name.indexOf('/');
  return { server: name.slice(0, at), method: name.slice(at + 1) };
};

describe('provider-neutral external service actions', () => {
  it('names the server and the object it read', () => {
    expect(normalizeServiceAction(call('linear/get_issue'), { id: 'KEY-1309' }).summary).toBe('Read Linear issue KEY-1309');
  });

  it.each([
    ['linear/list_comments', 'read', 'read-only', 'Listed Linear comments KEY-1'],
    ['notion/create_page', 'create', 'mutating', 'Created Notion page page-1'],
    ['gmail/send_message', 'communicate', 'mutating', 'Sent Gmail message message-1'],
    ['linear/update_issue', 'update', 'mutating', 'Updated Linear issue KEY-1'],
    ['gmail/delete_label', 'delete', 'destructive', 'Deleted Gmail label label-1'],
  ] as const)('classifies %s by capability rather than protocol', (name, effect, risk, summary) => {
    const input = name.includes('page') ? { pageId: 'page-1' }
      : name.includes('message') ? { id: 'message-1' }
        : name.includes('label') ? { id: 'label-1' }
          : { issueId: 'KEY-1' };
    expect(normalizeServiceAction(call(name), input)).toMatchObject({ effect, risk, summary });
  });

  it('uses annotations as evidence but never lets read-only lower destructive risk', () => {
    expect(normalizeServiceAction(call('gmail/delete_label'), {}, { readOnlyHint: true })).toMatchObject({
      effect: 'delete', risk: 'destructive',
    });
    expect(normalizeServiceAction(call('inventory/inspect'), {}, { readOnlyHint: true })).toMatchObject({
      effect: 'read', risk: 'read-only', confidence: 'schema',
    });
  });

  it('keeps an unknown capability unknown instead of styling it read-only', () => {
    expect(normalizeServiceAction(call('proxy/do_thing'), {})).toMatchObject({
      effect: 'execute', risk: 'unknown', confidence: 'unknown',
    });
  });

  it('finds a capability after service namespaces and qualifiers', () => {
    expect(normalizeServiceAction(call('linear/issues_get'), { issueId: 'KEY-2' })).toMatchObject({
      effect: 'read', risk: 'read-only', summary: 'Read Linear issues KEY-2',
    });
    expect(normalizeServiceAction(call('linear/batch_update_issues'), {})).toMatchObject({
      effect: 'update', risk: 'mutating', summary: 'Updated Linear batch issues',
    });
  });

  it('does not call applying or labelling an update a creation', () => {
    expect(normalizeServiceAction(call('workspace/apply_patch'), {})).toMatchObject({
      effect: 'update', risk: 'mutating', summary: 'Updated Workspace patch',
    });
    expect(normalizeServiceAction(call('linear/label_issue'), { issueId: 'KEY-3' })).toMatchObject({
      effect: 'update', risk: 'mutating', summary: 'Updated Linear issue KEY-3',
    });
  });

  it('uses read-only schema evidence ahead of a heuristic mutating word', () => {
    expect(normalizeServiceAction(call('preview/create_preview'), {}, { readOnlyHint: true })).toMatchObject({
      effect: 'read', risk: 'read-only', confidence: 'schema',
    });
  });

  it('understands recurring MCP browser and exploration capabilities', () => {
    expect(normalizeServiceAction(call('chrome-devtools/take_screenshot'))).toMatchObject({
      effect: 'read', risk: 'read-only',
    });
    expect(normalizeServiceAction(call('codegraph/codegraph_explore'))).toMatchObject({
      effect: 'search', risk: 'read-only',
    });
    expect(normalizeServiceAction(call('notion_notion/notion-fetch')).server).toBe('Notion');
  });

  it('classifies delegated Sentry tools by the inner capability', () => {
    expect(normalizeServiceAction(call('sentry/execute_sentry_tool'), { name: 'search_events', arguments: {} })).toMatchObject({
      effect: 'search', risk: 'read-only', summary: 'Searched Sentry events',
    });
    expect(normalizeServiceAction(call('sentry/execute_sentry_tool'), { name: 'create_uptime_monitor', arguments: {} })).toMatchObject({
      effect: 'create', risk: 'mutating', summary: 'Created Sentry uptime monitor',
    });
  });

  it('distinguishes browser observation, interaction, and artifact writes', () => {
    expect(normalizeServiceAction(call('chrome-devtools/click'))).toMatchObject({ effect: 'update', risk: 'mutating' });
    expect(normalizeServiceAction(call('chrome-devtools/new_page'))).toMatchObject({ effect: 'create', risk: 'mutating' });
    expect(normalizeServiceAction(call('chrome-devtools/take_screenshot'), { filePath: '/tmp/proof.png' })).toMatchObject({
      effect: 'create', risk: 'mutating', confidence: 'parsed',
    });
  });
});
