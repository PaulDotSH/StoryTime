<script lang="ts">
	import { api, message } from '#lib/api.ts';
	import AuthCard from '#lib/components/AuthCard.svelte';

	let email = $state('');
	let sent = $state(false);
	let error = $state('');

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		try {
			await api(fetch, '/auth/password/forgot', { body: { email } });
			sent = true;
		} catch (err) {
			error = message(err);
		}
	}
</script>

<AuthCard
	title="Reset your password"
	lede="Enter your email and we'll send you a link to choose a new password."
>
	{#if sent}
		<p class="alert alert-ok">
			If an account uses {email}, a reset link is on its way. It expires in an hour.
		</p>
	{:else}
		<form onsubmit={submit}>
			{#if error}<p class="alert alert-error" role="alert">{error}</p>{/if}
			<div class="field">
				<label for="email">Email</label>
				<input id="email" type="email" autocomplete="email" bind:value={email} required />
			</div>
			<button class="btn btn-primary" style="width:100%">Send reset link</button>
		</form>
	{/if}
	{#snippet footer()}<a class="link" href="/login">Back to sign in</a>{/snippet}
</AuthCard>
