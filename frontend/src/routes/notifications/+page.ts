import { redirect } from '@sveltejs/kit';
import { api } from '#lib/api.ts';
import type { Notification, Page } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, parent }) => {
	const { me } = await parent();
	if (!me) redirect(303, '/login?next=/notifications');
	return { inbox: await api<Page<Notification, number>>(fetch, '/notifications') };
};
