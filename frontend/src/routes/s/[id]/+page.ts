import { error } from '@sveltejs/kit';
import { apiOrNull } from '#lib/api.ts';
import type { Page, Part, Place, StoryView } from '#lib/types.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ fetch, params, parent }) => {
	const story = await apiOrNull<StoryView>(fetch, `/stories/${params.id}`);
	if (!story) error(404, 'Story not found');
	const [candidates, place, { me }] = await Promise.all([
		story.status === 'open'
			? apiOrNull<Page<Part>>(fetch, `/stories/${params.id}/candidates`)
			: Promise.resolve(null),
		apiOrNull<Place>(fetch, `/places/${story.place}`),
		parent()
	]);
	return {
		story,
		candidates: candidates ?? { items: [], next: null },
		myPerms: me ? (place?.my_perms ?? 0) : 0
	};
};
