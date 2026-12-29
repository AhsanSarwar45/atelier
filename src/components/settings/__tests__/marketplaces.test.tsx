/** Whether an account may add a marketplace is the provider's to decide. */
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { providerList } from '@/workbench/provider-list';

const ADD = { title: 'Add marketplace', what: 'Add a plugin marketplace by owner/repo or URL', placeholder: 'owner/repo or URL' };
const WHY = 'This account may not add marketplaces.';
let marketplaces: object = {};

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }), usePathname: () => '/', useSearchParams: () => new URLSearchParams() }));
vi.mock('@/lib/api', () => ({
  request: async () => {
    const kinds = [{ kind: 'plugins', label: 'Plugins', items: [] }, { kind: 'marketplaces', label: 'Marketplaces', items: [], ...marketplaces }];
    return new Response(JSON.stringify({ kinds }), { status: 200 });
  },
}));

afterEach(cleanup);

const { provider } = providerList().providers.find((one) => one.can.marketplaces === true)!;
const open = async (now: object) => {
  marketplaces = now;
  render(<ExtensionsPanel provider={provider} scope={{ kind: 'account' }} />);
  return screen.findByTestId('extensions-marketplaces');
};

it('an account that may not add a marketplace is told so, without a button', async () => {
  const list = await open({ cannotAdd: WHY });
  expect(list.textContent).toContain(WHY);
  expect(screen.queryByTestId('marketplace-add')).toBeNull();
});

it('an account that may add one has the button and no note', async () => {
  const list = await open({ add: ADD });
  expect(list.textContent).not.toContain(WHY);
  expect(screen.getByTestId('marketplace-add')).toBeTruthy();
});
