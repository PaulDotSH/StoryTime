<script lang="ts">
	import type { Snippet } from 'svelte';

	let {
		title,
		lede,
		children,
		footer
	}: { title: string; lede?: string; children: Snippet; footer?: Snippet } = $props();
</script>

<svelte:head><title>{title} · StoryTime</title></svelte:head>

<main class="narrow auth">
	<div class="panel panel-pad">
		<h1>{title}</h1>
		{#if lede}<p class="lede">{lede}</p>{/if}
		{@render children()}
	</div>
	{#if footer}<p class="foot">{@render footer()}</p>{/if}
</main>

<style>
	.auth {
		max-width: 440px !important;
		margin: 24px auto 0;
		width: 100%;
	}
	h1 {
		margin: 0 0 6px;
		font-size: 28px;
	}
	.lede {
		margin: 0 0 20px;
		color: var(--graphite);
	}
	.foot {
		text-align: center;
		color: var(--graphite);
		font-size: 14px;
	}
</style>
