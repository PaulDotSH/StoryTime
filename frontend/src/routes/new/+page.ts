import { redirect } from '@sveltejs/kit';
import { apiOrNull } from '#lib/api.ts';
import type { Place } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, url, parent }) => {
	const { me } = await parent();
	if (!me) redirect(303, `/login?next=${encodeURIComponent(url.pathname + url.search)}`);
	const slug = url.searchParams.get('place');
	const place = slug ? await apiOrNull<Place>(fetch, `/places/${slug}`) : null;
	return { place };
};
