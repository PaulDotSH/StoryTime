<script lang="ts">
	import { onMount } from 'svelte';
	import { invalidate } from '$app/navigation';
	import { page } from '$app/state';
	import { api, message } from '#lib/api.ts';
	import AuthCard from '#lib/components/AuthCard.svelte';

	let status = $state<'working' | 'done' | 'failed'>('working');
	let error = $state('');

	onMount(async () => {
		try {
			await api(fetch, '/auth/confirm', {
				body: { token: page.url.searchParams.get('token') ?? '' }
			});
			await invalidate('app:session');
			status = 'done';
		} catch (err) {
			error = message(err);
			status = 'failed';
		}
	});
</script>

<AuthCard title="Confirm your email">
	{#if status === 'working'}
		<p>Confirming…</p>
	{:else if status === 'done'}
		<p class="alert alert-ok">Your email is confirmed. You can write and vote now.</p>
		<a class="btn btn-primary" href="/">Find a story to continue</a>
	{:else}
		<p class="alert alert-error">{error}</p>
		<a class="btn" href="/settings">Send a new link</a>
	{/if}
</AuthCard>
