import { api, apiOrNull } from '#lib/api.ts';
import type { Profile, ShopBadge } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, parent }) => {
	const { me } = await parent();
	const [badges, profile] = await Promise.all([
		api<ShopBadge[]>(fetch, '/shop/badges'),
		me ? apiOrNull<Profile>(fetch, `/users/${me.username}`) : Promise.resolve(null)
	]);
	return { badges, owned: profile?.badges.map((b) => b.id) ?? [] };
};
