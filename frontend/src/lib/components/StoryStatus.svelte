<script lang="ts">
	import { clock } from '#lib/clock.svelte.ts';
	import { timeLeft } from '#lib/format.ts';
	import type { StoryStatus } from '#lib/types.ts';

	let {
		status,
		parts,
		nextCanonAt
	}: { status: StoryStatus; parts: number; nextCanonAt: string | null } = $props();

	const left = $derived(nextCanonAt ? timeLeft(nextCanonAt, clock.now) : null);
</script>

{#if status === 'open'}
	<span class="status-round">
		Round {parts + 1}
		{left ? `closes in ${left}` : 'is closing'}
	</span>
{:else if status === 'finished'}
	<span class="status-done">Finished in {parts} parts</span>
{:else if status === 'abandoned'}
	<span class="status-muted">Ended after {parts} {parts === 1 ? 'part' : 'parts'}</span>
{:else if status === 'pending'}
	<span class="status-muted">Waiting for approval</span>
{/if}
