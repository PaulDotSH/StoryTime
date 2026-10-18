<script lang="ts">
	import { goto, invalidate } from '$app/navigation';
	import { api, message } from '#lib/api.ts';
	import { timeAgo, profileHref } from '#lib/format.ts';
	import { PERMS, PERM_LABELS } from '#lib/types.ts';

	let { data } = $props();
	const place = $derived(data.place);
	const has = (p: number) => (data.place.my_perms & p) !== 0;
	const base = $derived(`/places/${data.place.slug}`);

	let notice = $state<{ ok: boolean; text: string } | null>(null);

	async function run(action: () => Promise<unknown>, ok: string) {
		notice = null;
		try {
			await action();
			notice = { ok: true, text: ok };
			await invalidate('app:mod');
		} catch (e) {
			notice = { ok: false, text: message(e) };
		}
	}

	// Place settings
	// svelte-ignore state_referenced_locally
	let settings = $state({
		description: data.place.description,
		rules: data.place.rules,
		require_approval: data.place.require_approval
	});

	// Tags, bans, moderators, transfer
	let tagName = $state('');
	let ban = $state({ username: '', reason: '', until: '' });
	let mod = $state({ username: '', perms: PERMS.REMOVE_CONTENT | PERMS.APPROVE_POSTS });
	let heir = $state('');
	let rejectReason = $state<Record<string, string>>({});
</script>

<svelte:head><title>Moderate {place.slug} · StoryTime</title></svelte:head>

<main class="wide">
	<div class="page-head">
		<div>
			<h1>Moderate {place.slug}</h1>
			<p><a class="link" href="/p/{place.slug}">Back to {place.slug}</a></p>
		</div>
	</div>
	{#if notice}<p class="alert {notice.ok ? 'alert-ok' : 'alert-error'}" role="status">{notice.text}</p>{/if}

	{#if has(PERMS.APPROVE_POSTS)}
		<section class="panel panel-pad">
			<h2>Waiting for approval <span class="count">{data.queue.length}</span></h2>
			{#if !place.require_approval}
				<p class="hint">Approval is off: new posts appear right away.</p>
			{/if}
			{#each data.queue as q (q.snippet_id)}
				<article class="queue-item">
					<div class="meta">
						<b>{q.kind === 'story' ? 'New story' : 'Continuation'}</b>
						<span>{q.kind === 'story' ? q.story_title : `in “${q.story_title}”`}</span>
						<span>by <a class="link" href={profileHref(q.author)}>{q.author}</a></span>
						<span>{timeAgo(q.created_at)}</span>
					</div>
					<p class="story-text-body">{q.body}</p>
					<div class="row">
						<button class="btn btn-small btn-primary" onclick={() => run(() => api(fetch, `/snippets/${q.snippet_id}/approve`, { method: 'POST' }), 'Approved.')}>Approve</button>
						<input type="text" placeholder="Reason (optional, shown to the author)" bind:value={rejectReason[q.snippet_id]} />
						<button class="btn btn-small btn-danger" onclick={() => run(() => api(fetch, `/snippets/${q.snippet_id}/reject`, { body: { reason: rejectReason[q.snippet_id] ?? '' } }), 'Rejected.')}>Reject</button>
					</div>
				</article>
			{:else}
				<p class="hint">Nothing to review.</p>
			{/each}
		</section>
	{/if}

	{#if has(PERMS.EDIT_PLACE)}
		<section class="panel panel-pad">
			<h2>Place settings</h2>
			<form
				onsubmit={(e) => {
					e.preventDefault();
					run(() => api(fetch, base, { method: 'PATCH', body: settings }), 'Saved.');
				}}
			>
				<div class="field"><label for="desc">Description</label><input id="desc" type="text" bind:value={settings.description} maxlength="500" required /></div>
				<div class="field"><label for="rules">Rules</label><textarea id="rules" bind:value={settings.rules} maxlength="5000"></textarea></div>
				<label class="check field"><input type="checkbox" bind:checked={settings.require_approval} /> Review new stories and continuations before they appear</label>
				<button class="btn btn-primary">Save settings</button>
			</form>
		</section>
	{/if}

	{#if has(PERMS.MANAGE_TAGS)}
		<section class="panel panel-pad">
			<h2>Tags</h2>
			<div class="chips">
				{#each place.tags as t (t.id)}
					<span class="tag">{t.name}
						<button aria-label="Delete tag {t.name}" onclick={() => run(() => api(fetch, `${base}/tags/${t.id}`, { method: 'DELETE' }), `Deleted ${t.name}.`)}>×</button>
					</span>
				{:else}<span class="hint">No tags yet.</span>{/each}
			</div>
			<form
				class="row"
				onsubmit={(e) => {
					e.preventDefault();
					run(() => api(fetch, `${base}/tags`, { body: { name: tagName } }), `Added ${tagName}.`).then(() => (tagName = ''));
				}}
			>
				<input type="text" placeholder="New tag" bind:value={tagName} maxlength="32" required />
				<button class="btn btn-small">Add tag</button>
			</form>
		</section>
	{/if}

	{#if has(PERMS.BAN_USERS)}
		<section class="panel panel-pad">
			<h2>Bans</h2>
			{#each data.bans as b (b.username)}
				<div class="list-row">
					<a class="link" href="/u/{b.username}">{b.username}</a>
					<span class="hint">{b.until ? `until ${new Date(b.until).toLocaleDateString()}` : 'permanent'}{b.reason ? `: ${b.reason}` : ''}</span>
					<button class="btn btn-small" onclick={() => run(() => api(fetch, `${base}/bans/${b.username}`, { method: 'DELETE' }), `Lifted the ban on ${b.username}.`)}>Lift ban</button>
				</div>
			{:else}<p class="hint">Nobody is banned.</p>{/each}
			<form
				class="row"
				onsubmit={(e) => {
					e.preventDefault();
					run(
						() => api(fetch, `${base}/bans/${ban.username}`, {
							method: 'PUT',
							body: { reason: ban.reason, until: ban.until ? new Date(ban.until).toISOString() : undefined }
						}),
						`Banned ${ban.username}.`
					).then(() => (ban = { username: '', reason: '', until: '' }));
				}}
			>
				<input type="text" placeholder="Username" bind:value={ban.username} required />
				<input type="text" placeholder="Reason" bind:value={ban.reason} maxlength="500" />
				<input type="datetime-local" bind:value={ban.until} title="Leave empty for a permanent ban" />
				<button class="btn btn-small btn-danger">Ban</button>
			</form>
		</section>
	{/if}

	<section class="panel panel-pad">
		<h2>Moderators</h2>
		{#each data.moderators as m (m.username)}
			<div class="list-row">
				<a class="link" href="/u/{m.username}">{m.username}</a>
				<span class="hint">{PERM_LABELS.filter(([bit]) => m.perms & bit).map(([, l]) => l).join(', ')}</span>
				{#if data.isOwner || m.username === data.me?.username}
					<button class="btn btn-small" onclick={() => run(() => api(fetch, `${base}/moderators/${m.username}`, { method: 'DELETE' }), m.username === data.me?.username ? 'You stepped down.' : `Removed ${m.username}.`)}>
						{m.username === data.me?.username ? 'Step down' : 'Remove'}
					</button>
				{/if}
			</div>
		{:else}<p class="hint">No moderators besides the owner.</p>{/each}

		{#if data.isOwner}
			<form
				class="mod-form"
				onsubmit={(e) => {
					e.preventDefault();
					run(() => api(fetch, `${base}/moderators/${mod.username}`, { method: 'PUT', body: { perms: mod.perms } }), `${mod.username} is now a moderator.`);
				}}
			>
				<input type="text" placeholder="Username" bind:value={mod.username} required />
				<fieldset>
					<legend class="visually-hidden">Permissions</legend>
					{#each PERM_LABELS as [bit, label] (bit)}
						<label class="check">
							<input type="checkbox" checked={(mod.perms & bit) !== 0} onchange={(e) => (mod.perms = e.currentTarget.checked ? mod.perms | bit : mod.perms & ~bit)} />
							{label}
						</label>
					{/each}
				</fieldset>
				<button class="btn btn-small btn-primary">Add or update moderator</button>
			</form>

			<h3>Hand over this place</h3>
			<form
				class="row"
				onsubmit={(e) => {
					e.preventDefault();
					if (!confirm(`Make ${heir} the owner of ${place.slug}? You'll lose owner rights.`)) return;
					run(() => api(fetch, `${base}/transfer`, { body: { new_owner: heir } }), `${heir} owns ${place.slug} now.`).then(() => goto(`/p/${place.slug}`));
				}}
			>
				<input type="text" placeholder="New owner's username" bind:value={heir} required />
				<button class="btn btn-small btn-danger">Transfer ownership</button>
			</form>
		{/if}
	</section>
</main>

<style>
	section {
		margin-bottom: 16px;
	}
	h2 {
		margin: 0 0 12px;
		font-size: 20px;
	}
	h3 {
		font-size: 16px;
		margin: 20px 0 8px;
	}
	.count {
		font-family: var(--sans);
		font-size: 14px;
		color: var(--fountain);
	}
	.hint {
		color: var(--graphite);
		font-size: 14px;
	}
	.queue-item {
		padding: 14px 0;
		border-top: 1px solid var(--rule);
	}
	.queue-item .story-text-body {
		font-size: 16px;
		margin: 8px 0;
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		align-items: center;
		margin-top: 10px;
	}
	.row input {
		flex: 1;
		min-width: 160px;
		width: auto;
	}
	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.tag button {
		border: 0;
		background: none;
		padding: 0 0 0 4px;
		color: var(--faint);
	}
	.list-row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px;
		padding: 8px 0;
		border-bottom: 1px solid var(--rule);
	}
	.list-row .btn {
		margin-left: auto;
	}
	.mod-form {
		margin-top: 14px;
		display: flex;
		flex-direction: column;
		gap: 10px;
		max-width: 420px;
	}
	fieldset {
		border: 0;
		padding: 0;
		margin: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
		font-size: 14px;
	}
</style>
