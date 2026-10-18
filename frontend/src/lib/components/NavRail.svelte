<script lang="ts">
	import { page } from '$app/state';
	import { placeColor } from '#lib/format.ts';
	import type { Me, PlaceSummary } from '#lib/types.ts';

	let { places, me }: { places: PlaceSummary[]; me: Me | null } = $props();

	const path = $derived(page.url.pathname);
	const sort = $derived(page.url.searchParams.get('sort'));
</script>

<nav class="nav" aria-label="Places">
	<h3>Reading</h3>
	<a href="/" class:on={path === '/' && !sort}>
		<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M3 11 12 4l9 7v9H3z" /></svg>
		Home
	</a>
	<a href="/?sort=closing" class:on={path === '/' && sort === 'closing'}>
		<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><circle cx="12" cy="12" r="8" /><path d="M12 8v4l3 2" /></svg>
		Closing soon
	</a>
	<a href="/?sort=finished" class:on={path === '/' && sort === 'finished'}>
		<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M6 3h12v18l-6-4-6 4z" /></svg>
		Finished stories
	</a>
	<h3>Places</h3>
	{#each places as p (p.slug)}
		<a href="/p/{p.slug}" class:on={path.startsWith(`/p/${p.slug}`)}>
			<span class="place-glyph" style:background={placeColor(p.slug)}>{p.slug[0]}</span>{p.slug}
		</a>
	{/each}
	{#if me}
		<h3>Writing</h3>
		<a href="/u/{me.username}" class:on={path === `/u/${me.username}`}>Your stories</a>
		<a href="/u/{me.username}?tab=snippets">Your parts</a>
	{/if}
</nav>
