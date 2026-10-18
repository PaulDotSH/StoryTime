<script lang="ts">
	import ClosingSoon from '#lib/components/ClosingSoon.svelte';
	import FeedList from '#lib/components/FeedList.svelte';
	import SortTabs from '#lib/components/SortTabs.svelte';
	import { placeColor, plural } from '#lib/format.ts';

	let { data } = $props();
	const place = $derived(data.place);
</script>

<svelte:head><title>{place.slug} · StoryTime</title></svelte:head>

<main>
	<div class="page-head">
		<span class="place-glyph" style:background={placeColor(place.slug)}>{place.slug[0]}</span>
		<div>
			<h1>{place.slug}</h1>
			<p>{place.description}</p>
		</div>
		<div class="actions">
			{#if place.my_perms}
				<a class="btn" href="/p/{place.slug}/mod">Moderate</a>
			{/if}
		</div>
	</div>

	{#if place.tags.length}
		<div class="tag-filter" aria-label="Filter by tag">
			<a class="chip" class:on={!data.tag} href="?{data.sort === 'hot' ? '' : `sort=${data.sort}`}">All</a>
			{#each place.tags as tag (tag.id)}
				<a
					class="chip"
					class:on={data.tag?.toLowerCase() === tag.name.toLowerCase()}
					href="?tag={encodeURIComponent(tag.name)}{data.sort === 'hot' ? '' : `&sort=${data.sort}`}"
					>{tag.name}</a
				>
			{/each}
		</div>
	{/if}

	<SortTabs sort={data.sort} />
	{#key data.path}
		<FeedList initial={data.feed} path={data.path} showPlace={false}>
			{#snippet empty()}
				<h2>{data.tag ? `No ${data.tag} stories yet` : 'No stories here yet'}</h2>
				<p>Be the first: open a story and let others write what happens next.</p>
				{#if data.me}<a class="btn btn-primary" href="/new?place={place.slug}">Start a story</a>{/if}
			{/snippet}
		</FeedList>
	{/key}
</main>

<aside class="side">
	<div class="panel">
		<h3>About {place.slug}</h3>
		<p>{place.description}</p>
		<p>
			{plural(place.open_stories, 'open story', 'open stories')}. Owned by
			<a class="link" href="/u/{place.owner}">{place.owner}</a>.
		</p>
		{#if place.require_approval}
			<p>New stories and continuations are reviewed by moderators before they appear.</p>
		{/if}
		{#if data.me}
			<a class="btn btn-primary" style="width:100%" href="/new?place={place.slug}"
				>Start a story in {place.slug}</a
			>
		{/if}
	</div>
	{#if place.rules.trim()}
		<div class="panel">
			<h3>Place rules</h3>
			<p class="rules">{place.rules}</p>
		</div>
	{/if}
	<ClosingSoon stories={data.closing} />
	{#if place.moderators.length}
		<div class="panel">
			<h3>Moderators</h3>
			<p>
				{#each place.moderators as m, i (m)}{i ? ', ' : ''}<a class="link" href="/u/{m}">{m}</a>{/each}
			</p>
		</div>
	{/if}
</aside>

<style>
	.tag-filter {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		margin-bottom: 12px;
	}
	.chip {
		padding: 3px 10px;
		border-radius: 999px;
		border: 1px solid var(--rule);
		background: var(--leaf);
		font-size: 13px;
		color: var(--graphite);
	}
	.chip.on {
		background: var(--ink);
		border-color: var(--ink);
		color: var(--paper);
	}
	.rules {
		white-space: pre-line;
	}
</style>
