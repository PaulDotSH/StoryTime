import { error } from '@sveltejs/kit';
import { api, apiOrNull } from '#lib/api.ts';
import type { Page, Place, Sort, StoryCard } from '#lib/types.ts';
import type { PageLoad } from './$types';

const SORTS: Sort[] = ['hot', 'new', 'top', 'closing', 'finished'];

export const load: PageLoad = async ({ fetch, params, url }) => {
	const requested = url.searchParams.get('sort') as Sort | null;
	const sort: Sort = requested && SORTS.includes(requested) ? requested : 'hot';
	const tag = url.searchParams.get('tag');
	const path =
		`/places/${params.slug}/stories?sort=${sort}` + (tag ? `&tag=${encodeURIComponent(tag)}` : '');

	const place = await apiOrNull<Place>(fetch, `/places/${params.slug}`);
	if (!place) error(404, 'No such place');
	const [feed, closing] = await Promise.all([
		apiOrNull<Page<StoryCard>>(fetch, path),
		api<Page<StoryCard>>(fetch, `/places/${params.slug}/stories?sort=closing&limit=5`)
	]);
	return { place, sort, tag, path, feed: feed ?? { items: [], next: null }, closing: closing.items };
};
