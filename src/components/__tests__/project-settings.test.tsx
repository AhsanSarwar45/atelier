import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { ProjectSettingsScreen } from '../project-settings-screen';

const mocks = vi.hoisted(() => ({ manifest: {
  schema_version: 1,
  project: { display_name: 'Keystone', summary: 'A workbench' },
}, updateSettings: vi.fn() }));
mocks.updateSettings.mockResolvedValue({ manifest: mocks.manifest, instructions: 'Start command: npm run dev' });
vi.mock('@/lib/api', () => ({
  providers: { settingsSchema: async () => ({ pages: [], layers: [], writes: { account: [], project: [] } }) },
  request: vi.fn().mockResolvedValue({ ok: true, json: async () => ({ library: { items: [], overrides: {} }, revision: 'one', source_revision: 'one', resolved: { revision: 'one', items: [] }, guidance: '', inherited: [] }) }),
  projects: {
    settings: vi.fn().mockResolvedValue({ manifest: mocks.manifest, instructions: 'Start command: npm run dev', path: '/data/project.toml' }),
    updateSettings: mocks.updateSettings,
    chatNamePreview: vi.fn().mockResolvedValue({ name: '' }),
    moveSettings: vi.fn(),
  },
}));
vi.mock('@/lib/db', () => ({ updateProject: vi.fn().mockResolvedValue({}) }));
vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
}));

describe('project settings', () => {
  it('shows and saves the policy values that drive the project', async () => {
    const shared = { projectId: 'p1', projectName: 'Keystone', projectPath: '/dev/keystone', tab: null, connector: null, onConnector: vi.fn(), onOpen: vi.fn(), onTab: vi.fn(), onHit: vi.fn(), backHref: '/', onUpdated: vi.fn(), onGone: vi.fn() };
    const { rerender } = render(<ProjectSettingsScreen {...shared} section="project" />);

    expect(await screen.findByDisplayValue('A workbench')).toBeVisible();
    expect(screen.queryByText(/task tracking/i)).toBeNull();

    rerender(<ProjectSettingsScreen {...shared} section="library" />);
    expect(await screen.findByDisplayValue('Start command: npm run dev')).toBeVisible();

    rerender(<ProjectSettingsScreen {...shared} section="project" />);
    fireEvent.change(screen.getByDisplayValue('A workbench'), { target: { value: 'Updated summary' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(mocks.updateSettings).toHaveBeenCalledWith('p1', expect.objectContaining({
      project: expect.objectContaining({ summary: 'Updated summary' }),
    }), 'Start command: npm run dev'));
  });

  /// The instructions are the only place a project's own wording lives now, so
  /// editing them has to reach the save the same way a manifest field does
  /// (bw-a9ln.5).
  it('saves an edit made to the instructions', async () => {
    const shared = { projectId: 'p1', projectName: 'Keystone', projectPath: '/dev/keystone', tab: null, connector: null, onConnector: vi.fn(), onOpen: vi.fn(), onTab: vi.fn(), onHit: vi.fn(), backHref: '/', onUpdated: vi.fn(), onGone: vi.fn() };
    render(<ProjectSettingsScreen {...shared} section="library" />);

    const editor = await screen.findByDisplayValue('Start command: npm run dev');
    fireEvent.change(editor, { target: { value: 'Never touch port 3008.' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save project instructions' }));

    await waitFor(() => expect(mocks.updateSettings).toHaveBeenCalledWith('p1', expect.anything(), 'Never touch port 3008.'));
  });
});
