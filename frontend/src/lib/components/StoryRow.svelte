<script lang="ts">
	import { compact, plural, profileHref } from '#lib/format.ts';
	import type { StoryCard } from '#lib/types.ts';
	import PageTicks from './PageTicks.svelte';
	import StoryStatus from './StoryStatus.svelte';

	let { story, showPlace = true }: { story: StoryCard; showPlace?: boolean } = $props();
</script>

<article class="row">
	<div class="score" title="Story score: votes on its canon parts">
		<b>{compact(story.score)}</b>
		<span>points</span>
	</div>
	<div class="body">
		<div class="meta">
			{#if showPlace}<a class="where" href="/p/{story.place}">{story.place}</a>{/if}
			<span>started by <a href={profileHref(story.author)}>{story.author}</a></span>
		</div>
		<h2><a href="/s/{story.id}">{story.title}</a></h2>
		<p class="excerpt">{story.excerpt}</p>
		<div class="foot">
			<span class="progress">
				<PageTicks parts={story.parts} max={story.max_parts} status={story.status} />
				<StoryStatus status={story.status} parts={story.parts} nextCanonAt={story.next_canon_at} />
			</span>
			{#if story.status === 'open'}<span>{plural(story.candidates, 'continuation')}</span>{/if}
			<span>{plural(story.comments, 'comment')}</span>
			{#each story.tags as tag (tag)}<span class="tag">{tag}</span>{/each}
		</div>
	</div>
</article>

<style>
	.row {
		display: grid;
		grid-template-columns: 52px minmax(0, 1fr);
		gap: 12px;
		padding: 16px 18px 16px 8px;
	}
	.row:hover {
		background: color-mix(in srgb, var(--paper) 45%, var(--leaf));
	}
	.score {
		display: flex;
		flex-direction: column;
		align-items: center;
		padding-top: 4px;
		font-variant-numeric: tabular-nums;
	}
	.score b {
		font-size: 15px;
	}
	.score span {
		font-size: 11px;
		color: var(--faint);
	}
	h2 {
		margin: 4px 0 6px;
		font-size: 21px;
		line-height: 1.25;
	}
	h2 a:hover {
		text-decoration: underline;
		text-decoration-thickness: 1px;
		text-underline-offset: 3px;
	}
	.excerpt {
		margin: 0 0 12px;
		font-family: var(--serif);
		color: var(--graphite);
		font-size: 15.5px;
		line-height: 1.6;
		max-width: 68ch;
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
		overflow: hidden;
	}
	.foot {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px 18px;
		font-size: 13px;
		color: var(--graphite);
	}
	.progress {
		display: inline-flex;
		align-items: center;
		gap: 8px;
	}
	@media (max-width: 760px) {
		.row {
			padding-right: 12px;
			grid-template-columns: 40px minmax(0, 1fr);
		}
	}
</style>
