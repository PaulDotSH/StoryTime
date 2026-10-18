import { api, apiOrNull } from '#lib/api.ts';
import type { PlotPointPacks, Profile, ShopBadge } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, parent }) => {
	const { me } = await parent();
	const [badges, packs, profile] = await Promise.all([
		api<ShopBadge[]>(fetch, '/shop/badges'),
		api<PlotPointPacks>(fetch, '/shop/plot-points/packs'),
		me ? apiOrNull<Profile>(fetch, `/users/${me.username}`) : Promise.resolve(null)
	]);
	return { badges, packs, owned: profile?.badges.map((b) => b.id) ?? [] };
};
