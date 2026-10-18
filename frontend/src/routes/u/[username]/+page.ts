import { error } from '@sveltejs/kit';
import { api, apiOrNull } from '#lib/api.ts';
import type { Page, Profile, StoryCard, WrittenComment, WrittenPart } from '#lib/types.ts';
import type { PageLoad } from './$types';

type Tab = 'stories' | 'snippets' | 'comments';

export const load: PageLoad = async ({ fetch, params, url }) => {
	const t = url.searchParams.get('tab');
	const tab: Tab = t === 'snippets' || t === 'comments' ? t : 'stories';
	const profile = await apiOrNull<Profile>(fetch, `/users/${params.username}`);
	if (!profile) error(404, 'No such user');
	const path = `/users/${params.username}/${tab}`;
	const list =
		tab === 'stories'
			? { tab, path, page: await api<Page<StoryCard>>(fetch, path) }
			: tab === 'snippets'
				? { tab, path, page: await api<Page<WrittenPart>>(fetch, path) }
				: { tab, path, page: await api<Page<WrittenComment>>(fetch, path) };
	return { profile, list };
};
