import { api, apiOrNull } from '#lib/api.ts';
import type { Me, PlaceSummary } from '#lib/types.ts';
import type { LayoutLoad } from './$types';

export const load: LayoutLoad = async ({ fetch, depends }) => {
	depends('app:session');
	const [me, places] = await Promise.all([
		apiOrNull<Me>(fetch, '/me'),
		api<PlaceSummary[]>(fetch, '/places')
	]);
	const unread = me
		? (await api<{ count: number }>(fetch, '/notifications/unread-count')).count
		: 0;
	return { me, places, unread };
};
