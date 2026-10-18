<script lang="ts">
	import { clock } from '#lib/clock.svelte.ts';
	import { timeLeft } from '#lib/format.ts';
	import type { StoryCard } from '#lib/types.ts';

	let { stories }: { stories: StoryCard[] } = $props();
</script>

{#if stories.length}
	<div class="panel">
		<h3>Closing soon</h3>
		<ul>
			{#each stories as s (s.id)}
				<li>
					<a href="/s/{s.id}">{s.title}</a>
					<span>{s.next_canon_at ? (timeLeft(s.next_canon_at, clock.now) ?? 'now') : ''}</span>
				</li>
			{/each}
		</ul>
	</div>
{/if}

<style>
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	li {
		display: flex;
		justify-content: space-between;
		gap: 10px;
		padding: 7px 0;
		font-size: 14px;
	}
	li + li {
		border-top: 1px solid var(--rule);
	}
	a {
		font-family: var(--serif);
	}
	a:hover {
		text-decoration: underline;
	}
	span {
		color: var(--fountain);
		font-weight: 600;
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
</style>
