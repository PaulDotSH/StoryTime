<script lang="ts">
	import { clock } from '#lib/clock.svelte.ts';

	// The ring drains as the round runs out (rounds are 24 hours).
	let { until, roundMs = 24 * 3600 * 1000 }: { until: string; roundMs?: number } = $props();

	const R = 15;
	const C = 2 * Math.PI * R;
	const left = $derived(
		Math.min(1, Math.max(0, (new Date(until).getTime() - clock.now) / roundMs))
	);
</script>

<svg class="clock" viewBox="0 0 36 36" aria-hidden="true">
	<circle class="track" cx="18" cy="18" r={R} />
	<circle class="left" cx="18" cy="18" r={R} stroke-dasharray={C} stroke-dashoffset={C * (1 - left)} />
</svg>

<style>
	.clock {
		width: 36px;
		height: 36px;
	}
	circle {
		fill: var(--paper);
		stroke-width: 3;
	}
	.track {
		stroke: var(--rule);
	}
	.left {
		fill: none;
		stroke: var(--fountain);
		stroke-linecap: round;
		transform: rotate(-90deg);
		transform-origin: 50% 50%;
		transition: stroke-dashoffset 0.6s ease;
	}
</style>
