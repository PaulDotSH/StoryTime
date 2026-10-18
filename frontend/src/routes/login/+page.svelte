<script lang="ts">
	import { goto, invalidate } from '$app/navigation';
	import { page } from '$app/state';
	import { api, message } from '#lib/api.ts';
	import AuthCard from '#lib/components/AuthCard.svelte';

	let login = $state('');
	let password = $state('');
	let error = $state('');
	let busy = $state(false);

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = '';
		try {
			await api(fetch, '/auth/login', { body: { login, password } });
			await invalidate('app:session');
			await goto(page.url.searchParams.get('next') ?? '/');
		} catch (err) {
			error = message(err);
		} finally {
			busy = false;
		}
	}
</script>

<AuthCard title="Sign in" lede="Pick up the stories you're following.">
	<form onsubmit={submit}>
		{#if error}<p class="alert alert-error" role="alert">{error}</p>{/if}
		<div class="field">
			<label for="login">Username or email</label>
			<input id="login" type="text" autocomplete="username" bind:value={login} required />
		</div>
		<div class="field">
			<label for="password">Password</label>
			<input
				id="password"
				type="password"
				autocomplete="current-password"
				bind:value={password}
				required
			/>
			<a class="hint link" href="/forgot">Forgot your password?</a>
		</div>
		<button class="btn btn-primary" style="width:100%" disabled={busy}>Sign in</button>
	</form>
	{#snippet footer()}New here? <a class="link" href="/register">Create an account</a>{/snippet}
</AuthCard>
