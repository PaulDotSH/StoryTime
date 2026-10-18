<script lang="ts">
	import { goto, invalidate } from '$app/navigation';
	import { api, message } from '#lib/api.ts';
	import { timeAgo } from '#lib/format.ts';

	let { data } = $props();
	const me = $derived(data.me!);

	let resent = $state('');
	let pw = $state({ current: '', next: '', msg: '', err: '' });
	let em = $state({ email: '', password: '', msg: '', err: '' });
	let del = $state({ password: '', sure: false, err: '' });

	async function resend() {
		try {
			await api(fetch, '/auth/resend', { method: 'POST' });
			resent = `We sent a new link to ${me.email}.`;
		} catch (e) {
			resent = message(e);
		}
	}

	async function changePassword(e: SubmitEvent) {
		e.preventDefault();
		pw.msg = pw.err = '';
		try {
			await api(fetch, '/me/password', { body: { current: pw.current, new: pw.next } });
			pw = { current: '', next: '', msg: 'Password changed. Other devices have been signed out.', err: '' };
		} catch (err) {
			pw.err = message(err);
		}
	}

	async function changeEmail(e: SubmitEvent) {
		e.preventDefault();
		em.msg = em.err = '';
		try {
			await api(fetch, '/me/email', { method: 'PUT', body: { email: em.email, password: em.password } });
			em = { email: '', password: '', msg: 'Email changed. Check your inbox to confirm it.', err: '' };
			await invalidate('app:session');
		} catch (err) {
			em.err = message(err);
		}
	}

	async function deleteAccount(e: SubmitEvent) {
		e.preventDefault();
		del.err = '';
		try {
			await api(fetch, '/me', { method: 'DELETE', body: { password: del.password } });
			await goto('/', { invalidateAll: true });
		} catch (err) {
			del.err = message(err);
		}
	}

	const reasons: Record<string, string> = {
		purchase: 'Bought PlotPoints',
		badge: 'Badge',
		award: 'Award',
		refund: 'Refund',
		admin: 'Adjustment'
	};
</script>

<svelte:head><title>Settings · StoryTime</title></svelte:head>

<main class="narrow">
	<div class="page-head"><h1>Settings</h1></div>

	<section class="panel panel-pad">
		<h2>Account</h2>
		<dl>
			<dt>Username</dt><dd>{me.username}</dd>
			<dt>Email</dt>
			<dd>
				{me.email}
				{#if me.role === 'unconfirmed'}
					<span class="warn">not confirmed</span>
					<button class="btn btn-small" onclick={resend}>Resend confirmation link</button>
				{/if}
			</dd>
			<dt>Karma</dt><dd>{me.karma.toLocaleString()}</dd>
		</dl>
		{#if resent}<p class="alert alert-info">{resent}</p>{/if}
	</section>

	<section class="panel panel-pad">
		<h2>Change password</h2>
		<form onsubmit={changePassword}>
			{#if pw.err}<p class="alert alert-error">{pw.err}</p>{/if}
			{#if pw.msg}<p class="alert alert-ok">{pw.msg}</p>{/if}
			<div class="field"><label for="cur">Current password</label><input id="cur" type="password" autocomplete="current-password" bind:value={pw.current} required /></div>
			<div class="field"><label for="new">New password</label><input id="new" type="password" autocomplete="new-password" bind:value={pw.next} required minlength="8" /></div>
			<button class="btn btn-primary">Change password</button>
		</form>
	</section>

	<section class="panel panel-pad">
		<h2>Change email</h2>
		<form onsubmit={changeEmail}>
			{#if em.err}<p class="alert alert-error">{em.err}</p>{/if}
			{#if em.msg}<p class="alert alert-ok">{em.msg}</p>{/if}
			<div class="field"><label for="email">New email</label><input id="email" type="email" bind:value={em.email} required /></div>
			<div class="field"><label for="empw">Password</label><input id="empw" type="password" autocomplete="current-password" bind:value={em.password} required /><span class="hint">You'll need to confirm the new address before writing again.</span></div>
			<button class="btn btn-primary">Change email</button>
		</form>
	</section>

	<section class="panel panel-pad">
		<h2>PlotPoints <span class="balance">{me.plot_points.toLocaleString()}</span></h2>
		{#if data.ledger.items.length}
			<table>
				<tbody>
					{#each data.ledger.items as e (e.id)}
						<tr>
							<td>{reasons[e.reason]}</td>
							<td class="when">{timeAgo(e.created_at)}</td>
							<td class="amount" class:plus={e.delta > 0}>{e.delta > 0 ? '+' : ''}{e.delta.toLocaleString()}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{:else}
			<p class="hint">No PlotPoints activity yet.</p>
		{/if}
		<a class="btn" href="/shop">Badge shop</a>
	</section>

	<section class="panel panel-pad">
		<h2>Your data</h2>
		<p class="hint">Download everything StoryTime stores about you as a JSON file: your profile, email, stories, parts, comments, votes, badges, PlotPoints history and notifications.</p>
		<a class="btn" href="/api/me/export" download>Export my data</a>
	</section>

	<section class="panel panel-pad danger">
		<h2>Delete account</h2>
		<p class="hint">
			Your username, email, password, votes, badges and notifications are erased and you're signed out everywhere.
			Stories, parts and comments you wrote stay up, credited to <i>[deleted]</i>. Places you own are handed to the StoryTime team.
			This can't be undone.
		</p>
		<form onsubmit={deleteAccount}>
			{#if del.err}<p class="alert alert-error">{del.err}</p>{/if}
			<div class="field"><label for="delpw">Password</label><input id="delpw" type="password" autocomplete="current-password" bind:value={del.password} required /></div>
			<label class="check"><input type="checkbox" bind:checked={del.sure} required /> I understand my account can't be restored.</label>
			<button class="btn btn-danger" disabled={!del.sure}>Delete my account</button>
		</form>
	</section>
</main>

<style>
	section {
		margin-bottom: 16px;
	}
	h2 {
		margin: 0 0 14px;
		font-size: 20px;
	}
	dl {
		display: grid;
		grid-template-columns: 110px 1fr;
		gap: 8px 12px;
		margin: 0;
	}
	dt {
		color: var(--graphite);
	}
	dd {
		margin: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		align-items: center;
	}
	.warn {
		color: var(--ribbon);
		font-weight: 600;
		font-size: 13px;
	}
	.balance {
		font-family: var(--sans);
		font-size: 16px;
		color: var(--fountain);
		margin-left: 8px;
	}
	table {
		width: 100%;
		border-collapse: collapse;
		margin-bottom: 14px;
		font-size: 14px;
	}
	td {
		padding: 7px 0;
		border-bottom: 1px solid var(--rule);
	}
	.when {
		color: var(--graphite);
	}
	.amount {
		text-align: right;
		font-weight: 600;
		font-variant-numeric: tabular-nums;
	}
	.amount.plus {
		color: var(--ok);
	}
	.hint {
		color: var(--graphite);
	}
	.danger h2 {
		color: var(--ribbon);
	}
	.check {
		display: flex;
		gap: 8px;
		align-items: center;
		margin-bottom: 14px;
		font-size: 14px;
	}
</style>
