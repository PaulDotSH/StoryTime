<script lang="ts">
	import Comments from './Comments.svelte';
	import VoteButtons from './VoteButtons.svelte';
	import { api, message } from '#lib/api.ts';
	import { timeAgo, profileHref } from '#lib/format.ts';
	import type { Comment, Me, Page } from '#lib/types.ts';

	/** One level of a comment thread; replies load on demand through the same component. */
	let {
		snippetId,
		me,
		parent = null,
		canModerate = false
	}: { snippetId: string; me: Me | null; parent?: string | null; canModerate?: boolean } = $props();

	let items = $state<Comment[]>([]);
	let next = $state<string | null>(null);
	let loaded = $state(false);
	let error = $state('');
	let draft = $state('');
	let posting = $state(false);
	let replyTo = $state<string | null>(null);
	let replyDraft = $state('');
	let openReplies = $state<Record<string, boolean>>({});

	const base = $derived(
		`/snippets/${snippetId}/comments` + (parent ? `?parent=${parent}` : '')
	);
	const canWrite = $derived(!!me && me.role !== 'unconfirmed');

	async function load(cursor: string | null = null) {
		error = '';
		try {
			const sep = base.includes('?') ? '&' : '?';
			const page = await api<Page<Comment>>(fetch, cursor ? `${base}${sep}cursor=${encodeURIComponent(cursor)}` : base);
			items = cursor ? [...items, ...page.items] : page.items;
			next = page.next;
		} catch (e) {
			error = message(e);
		} finally {
			loaded = true;
		}
	}

	$effect(() => {
		load();
	});

	async function post(body: string, parentId: string | null) {
		posting = true;
		error = '';
		try {
			await api(fetch, `/snippets/${snippetId}/comments`, { body: { body, parent_id: parentId } });
			if (parentId) {
				replyTo = null;
				replyDraft = '';
				openReplies[parentId] = false;
				await load();
				openReplies[parentId] = true;
			} else {
				draft = '';
				await load();
			}
		} catch (e) {
			error = message(e);
		} finally {
			posting = false;
		}
	}

	async function remove(c: Comment) {
		if (!confirm('Delete this comment?')) return;
		try {
			await api(fetch, `/comments/${c.id}`, { method: 'DELETE' });
			await load();
		} catch (e) {
			error = message(e);
		}
	}
</script>

<div class="thread" class:nested={!!parent}>
	{#if !parent && canWrite}
		<form
			class="new"
			onsubmit={(e) => {
				e.preventDefault();
				post(draft, null);
			}}
		>
			<textarea bind:value={draft} placeholder="What did you think of this part?" rows="2" maxlength="5000" required></textarea>
			<button class="btn btn-small btn-primary" disabled={posting || !draft.trim()}>Comment</button>
		</form>
	{/if}
	{#if error}<p class="alert alert-error">{error}</p>{/if}
	{#if loaded && items.length === 0 && !parent}
		<p class="none">No comments yet{canWrite ? '. Start the conversation.' : '.'}</p>
	{/if}
	<ul>
		{#each items as c (c.id)}
			<li>
				<div class="head">
					{#if c.deleted}
						<span class="gone">[deleted]</span>
					{:else}
						<a href={profileHref(c.author)}><b>{c.author}</b></a>
					{/if}
					<span>{timeAgo(c.created_at)}</span>
					{#if c.edited_at && !c.deleted}<span>edited</span>{/if}
				</div>
				{#if !c.deleted}<p class="body">{c.body}</p>{/if}
				<div class="tools">
					{#if !c.deleted}
						<VoteButtons
							small
							bind:score={c.score}
							bind:myVote={c.my_vote}
							endpoint="/comments/{c.id}/vote"
							signedIn={!!me}
							blocked={me && c.author === me.username ? "You can't vote on your own comment." : null}
						/>
						{#if canWrite}
							<button onclick={() => (replyTo = replyTo === c.id ? null : c.id)}>Reply</button>
						{/if}
						{#if me && (c.author === me.username || canModerate)}
							<button onclick={() => remove(c)}>Delete</button>
						{/if}
					{/if}
					{#if c.replies}
						<button onclick={() => (openReplies[c.id] = !openReplies[c.id])}>
							{openReplies[c.id] ? 'Hide replies' : `${c.replies} ${c.replies === 1 ? 'reply' : 'replies'}`}
						</button>
					{/if}
				</div>
				{#if replyTo === c.id}
					<form
						class="new reply"
						onsubmit={(e) => {
							e.preventDefault();
							post(replyDraft, c.id);
						}}
					>
						<textarea bind:value={replyDraft} placeholder="Reply to {c.author}" rows="2" maxlength="5000" required></textarea>
						<button class="btn btn-small btn-primary" disabled={posting || !replyDraft.trim()}>Reply</button>
					</form>
				{/if}
				{#if openReplies[c.id]}
					<Comments {snippetId} {me} parent={c.id} {canModerate} />
				{/if}
			</li>
		{/each}
	</ul>
	{#if next}
		<button class="more" onclick={() => load(next)}>Show more comments</button>
	{/if}
</div>

<style>
	.thread {
		margin-top: 12px;
	}
	.thread.nested {
		margin: 6px 0 0 6px;
		padding-left: 14px;
		border-left: 2px solid var(--rule);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	li {
		padding: 10px 0 4px;
	}
	.head {
		display: flex;
		gap: 10px;
		font-size: 13px;
		color: var(--graphite);
	}
	.head b {
		color: var(--ink);
	}
	.gone {
		color: var(--faint);
	}
	.body {
		margin: 4px 0 4px;
		white-space: pre-line;
		max-width: 70ch;
	}
	.tools {
		display: flex;
		align-items: center;
		gap: 12px;
		font-size: 13px;
		color: var(--graphite);
	}
	.tools button:not(.vote) {
		border: 0;
		background: none;
		padding: 0;
		color: inherit;
		font-weight: 600;
	}
	.tools button:not(.vote):hover {
		color: var(--ink);
	}
	.new {
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		gap: 8px;
		margin-bottom: 8px;
	}
	.new textarea {
		min-height: 64px;
	}
	.none {
		color: var(--graphite);
		font-size: 14px;
	}
</style>
