<script lang="ts">
	import { page } from '$app/state';
	import { api, message } from '#lib/api.ts';
	import AuthCard from '#lib/components/AuthCard.svelte';

	let password = $state('');
	let done = $state(false);
	let error = $state('');

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		try {
			await api(fetch, '/auth/password/reset', {
				body: { token: page.url.searchParams.get('token') ?? '', password }
			});
			done = true;
		} catch (err) {
			error = message(err);
		}
	}
</script>

<AuthCard title="Choose a new password">
	{#if done}
		<p class="alert alert-ok">Password changed. You've been signed out everywhere.</p>
		<a class="btn btn-primary" href="/login">Sign in</a>
	{:else}
		<form onsubmit={submit}>
			{#if error}<p class="alert alert-error" role="alert">{error}</p>{/if}
			<div class="field">
				<label for="password">New password</label>
				<input
					id="password"
					type="password"
					autocomplete="new-password"
					bind:value={password}
					required
					minlength="8"
				/>
			</div>
			<button class="btn btn-primary" style="width:100%">Save password</button>
		</form>
	{/if}
</AuthCard>
