<script lang="ts">
	import { page } from '$app/state';
	import type { Sort } from '#lib/types.ts';

	let { sort }: { sort: Sort } = $props();

	const tabs: [Sort, string][] = [
		['hot', 'Hot'],
		['new', 'New'],
		['top', 'Top'],
		['closing', 'Closing soon'],
		['finished', 'Finished']
	];

	function href(s: Sort) {
		const params = new URLSearchParams(page.url.search);
		params.delete('cursor');
		if (s === 'hot') params.delete('sort');
		else params.set('sort', s);
		const q = params.toString();
		return q ? `?${q}` : page.url.pathname;
	}
</script>

<div class="tabs" role="tablist">
	{#each tabs as [value, label] (value)}
		<a class="tab" class:on={sort === value} role="tab" aria-selected={sort === value} href={href(value)}>{label}</a>
	{/each}
</div>
