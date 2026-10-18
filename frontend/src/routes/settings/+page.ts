import { redirect } from '@sveltejs/kit';
import { api } from '#lib/api.ts';
import type { LedgerEntry, Page } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, parent }) => {
	const { me } = await parent();
	if (!me) redirect(303, '/login?next=/settings');
	return { ledger: await api<Page<LedgerEntry, number>>(fetch, '/me/ledger?limit=10') };
};
