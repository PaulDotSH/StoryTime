<script lang="ts">
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { invalidate } from '$app/navigation';
	import { api, message } from '#lib/api.ts';
	import type { CheckoutStatus } from '#lib/types.ts';

	let { data } = $props();

	const sessionId = page.url.searchParams.get('session_id') ?? '';
	let status = $state<CheckoutStatus | null>(null);
	let error = $state('');
	let gaveUp = $state(false);

	// Stripe redirects here before (or right after) its webhook arrives, so poll briefly.
	onMount(() => {
		if (!sessionId || !data.me) return;
		let tries = 0;
		let timer: ReturnType<typeof setTimeout>;
		const check = async () => {
			try {
				status = await api<CheckoutStatus>(fetch, `/shop/plot-points/sessions/${encodeURIComponent(sessionId)}`);
				if (status.credited) {
					await invalidate('app:session');
					return;
				}
			} catch (e) {
				error = message(e);
				return;
			}
			if (++tries < 20) timer = setTimeout(check, 1500);
			else gaveUp = true;
		};
		check();
		return () => clearTimeout(timer);
	});
</script>

<svelte:head><title>Thanks for your purchase · StoryTime</title></svelte:head>

<main class="narrow">
	<div class="panel panel-pad">
		{#if !data.me}
			<h1>Payment received</h1>
			<p><a href="/login?next=/shop">Sign in</a> to see your PlotPoints.</p>
		{:else if status?.credited}
			<h1>{status.points?.toLocaleString()} PlotPoints added</h1>
			<p>Your balance is now <strong>{status.plot_points.toLocaleString()} PlotPoints</strong>.</p>
			<p><a class="btn btn-primary" href="/shop">Back to the shop</a></p>
		{:else if error}
			<h1>Payment received</h1>
			<p class="alert alert-error" role="alert">{error}</p>
		{:else if gaveUp}
			<h1>Payment received</h1>
			<p>Stripe hasn't confirmed it to us yet. Your PlotPoints will show up as soon as it does; you'll get a notification.</p>
			<p><a class="btn" href="/shop">Back to the shop</a></p>
		{:else}
			<h1>Payment received</h1>
			<p role="status">Waiting for Stripe to confirm it…</p>
		{/if}
	</div>
</main>

<style>
	h1 {
		margin-top: 0;
	}
</style>
