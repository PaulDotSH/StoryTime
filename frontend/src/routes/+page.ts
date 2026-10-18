import { api } from '#lib/api.ts';
import type { Page, Sort, StoryCard } from '#lib/types.ts';
import type { PageLoad } from './$types';

const SORTS: Sort[] = ['hot', 'new', 'top', 'closing', 'finished'];

export const load: PageLoad = async ({ fetch, url }) => {
	const requested = url.searchParams.get('sort') as Sort | null;
	const sort: Sort = requested && SORTS.includes(requested) ? requested : 'hot';
	const path = `/feed?sort=${sort}`;
	const [feed, closing] = await Promise.all([
		api<Page<StoryCard>>(fetch, path),
		api<Page<StoryCard>>(fetch, '/feed?sort=closing&limit=5')
	]);
	return { sort, path, feed, closing: closing.items };
};
