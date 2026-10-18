<script lang="ts">
	import type { Snippet } from 'svelte';
	import { api, message } from '#lib/api.ts';
	import type { Page, StoryCard } from '#lib/types.ts';
	import StoryRow from './StoryRow.svelte';

	// `path` is the API path for this feed; more pages are fetched with `&cursor=`.
	let {
		initial,
		path,
		showPlace = true,
		empty
	}: { initial: Page<StoryCard>; path: string; showPlace?: boolean; empty: Snippet } = $props();

	// Remount (via {#key}) to switch feeds; this only appends further pages.
	// svelte-ignore state_referenced_locally
	let items = $state(initial.items);
	// svelte-ignore state_referenced_locally
	let next = $state(initial.next);
	let loading = $state(false);
	let error = $state('');

	async function more() {
		if (!next) return;
		loading = true;
		error = '';
		try {
			const sep = path.includes('?') ? '&' : '?';
			const page = await api<Page<StoryCard>>(fetch, `${path}${sep}cursor=${encodeURIComponent(next)}`);
			items = [...items, ...page.items];
			next = page.next;
		} catch (e) {
			error = message(e);
		} finally {
			loading = false;
		}
	}
</script>

{#if items.length === 0}
	<div class="panel empty">{@render empty()}</div>
{:else}
	<div class="panel">
		<ul class="feed">
			{#each items as story (story.id)}
				<li><StoryRow {story} {showPlace} /></li>
			{/each}
		</ul>
	</div>
	{#if error}<p class="alert alert-error">{error}</p>{/if}
	{#if next}
		<button class="more" onclick={more} disabled={loading}>{loading ? 'Loading…' : 'Show more stories'}</button>
	{/if}
{/if}
