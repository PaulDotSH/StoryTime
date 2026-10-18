<script lang="ts">
	import { goto, invalidate } from '$app/navigation';
	import { api, message } from '#lib/api.ts';
	import AuthCard from '#lib/components/AuthCard.svelte';

	let username = $state('');
	let email = $state('');
	let password = $state('');
	let error = $state('');
	let busy = $state(false);

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = '';
		try {
			await api(fetch, '/auth/register', { body: { username, email, password } });
			await invalidate('app:session');
			await goto('/');
		} catch (err) {
			error = message(err);
		} finally {
			busy = false;
		}
	}
</script>

<AuthCard title="Join StoryTime" lede="Write the next part of someone's story, or start your own.">
	<form onsubmit={submit}>
		{#if error}<p class="alert alert-error" role="alert">{error}</p>{/if}
		<div class="field">
			<label for="username">Username</label>
			<input
				id="username"
				type="text"
				autocomplete="username"
				bind:value={username}
				required
				minlength="3"
				maxlength="24"
				pattern="[A-Za-z0-9_]+"
			/>
			<span class="hint">3–24 characters: letters, numbers and underscores.</span>
		</div>
		<div class="field">
			<label for="email">Email</label>
			<input id="email" type="email" autocomplete="email" bind:value={email} required />
			<span class="hint">We'll send a link to confirm it before you can post.</span>
		</div>
		<div class="field">
			<label for="password">Password</label>
			<input
				id="password"
				type="password"
				autocomplete="new-password"
				bind:value={password}
				required
				minlength="8"
				maxlength="128"
			/>
			<span class="hint">At least 8 characters.</span>
		</div>
		<button class="btn btn-primary" style="width:100%" disabled={busy}>Create account</button>
	</form>
	{#snippet footer()}Already have an account? <a class="link" href="/login">Sign in</a>{/snippet}
</AuthCard>
