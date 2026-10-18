<script lang="ts">
	import { page } from '$app/state';
</script>

<svelte:head><title>{page.status} · StoryTime</title></svelte:head>

<main class="wide">
	<div class="panel empty">
		{#if page.status === 404}
			<h2>This page isn't here</h2>
			<p>It may have been removed, or the link is wrong.</p>
		{:else}
			<h2>Something went wrong</h2>
			<p>{page.error?.message}</p>
		{/if}
		<a class="btn" href="/">Back to the front page</a>
	</div>
</main>
