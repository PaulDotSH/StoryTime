import { error, redirect } from '@sveltejs/kit';
import { api, apiOrNull } from '#lib/api.ts';
import type { Ban, Moderator, Place, QueueItem } from '#lib/types.ts';
import { PERMS } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, params, parent, depends }) => {
	depends('app:mod');
	const { me } = await parent();
	if (!me) redirect(303, `/login?next=/p/${params.slug}/mod`);
	const place = await apiOrNull<Place>(fetch, `/places/${params.slug}`);
	if (!place) error(404, 'No such place');
	if (!place.my_perms) error(403, "You don't moderate this place.");

	const has = (p: number) => (place.my_perms & p) !== 0;
	const [queue, bans, moderators] = await Promise.all([
		has(PERMS.APPROVE_POSTS) ? api<QueueItem[]>(fetch, `/places/${params.slug}/queue`) : [],
		has(PERMS.BAN_USERS) ? api<Ban[]>(fetch, `/places/${params.slug}/bans`) : [],
		api<Moderator[]>(fetch, `/places/${params.slug}/moderators`)
	]);
	const isOwner = place.owner === me.username || me.role === 'admin';
	return { place, queue, bans, moderators, isOwner };
};
