<script lang="ts">
	import ClosingSoon from '#lib/components/ClosingSoon.svelte';
	import FeedList from '#lib/components/FeedList.svelte';
	import SortTabs from '#lib/components/SortTabs.svelte';

	let { data } = $props();
</script>

<svelte:head><title>StoryTime</title></svelte:head>

<main>
	<div class="page-head">
		<div>
			<h1>Stories in progress</h1>
			<p>Every 24 hours the most-voted continuation becomes the next part.</p>
		</div>
	</div>
	<SortTabs sort={data.sort} />
	{#key data.path}
		<FeedList initial={data.feed} path={data.path}>
			{#snippet empty()}
				<h2>No stories here yet</h2>
				<p>Open a place on the left and start one.</p>
			{/snippet}
		</FeedList>
	{/key}
</main>

<aside class="side">
	{#if !data.me}
		<div class="panel">
			<h3>How it works</h3>
			<p>
				Someone opens a story. Everyone writes what happens next. Votes pick one continuation each
				day, and the story grows part by part until it ends.
			</p>
			<a class="btn btn-primary" style="width:100%" href="/register">Join and start writing</a>
		</div>
	{/if}
	<ClosingSoon stories={data.closing} />
</aside>
