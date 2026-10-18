<script lang="ts">
	import type { StoryStatus } from '#lib/types.ts';

	// One tick per possible part: filled = canon, ring = the open round, blank = still possible.
	let { parts, max, status }: { parts: number; max: number; status: StoryStatus } = $props();

	const ticks = $derived(
		Array.from({ length: status === 'open' ? max : parts }, (_, i) =>
			i < parts ? 'canon' : i === parts && status === 'open' ? 'open' : 'blank'
		)
	);
	const label = $derived(
		status === 'open'
			? `${parts} of up to ${max} parts written, part ${parts + 1} being decided`
			: `${parts} parts`
	);
</script>

<span class="pages" role="img" aria-label={label}>
	{#each ticks as t, i (i)}<i class="pg {t}" class:muted={status === 'abandoned'}></i>{/each}
</span>

<style>
	.pages {
		display: inline-flex;
		align-items: center;
		gap: 3px;
	}
	.pg {
		width: 9px;
		height: 13px;
		border-radius: 2px;
		background: var(--rule);
	}
	.pg.canon {
		background: var(--ribbon);
	}
	.pg.canon.muted {
		background: var(--faint);
	}
	.pg.open {
		background: none;
		border: 2px solid var(--fountain);
		border-radius: 50%;
		width: 12px;
		height: 12px;
		margin: 0 1px;
	}
</style>
