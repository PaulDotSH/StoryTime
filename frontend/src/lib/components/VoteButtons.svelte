<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, message } from '#lib/api.ts';
	import { compact } from '#lib/format.ts';

	/**
	 * Up/down votes with an optimistic update. `endpoint` is e.g. `/snippets/<id>/vote`.
	 * `blocked` explains why voting isn't possible (own writing, round closed...).
	 */
	let {
		score = $bindable(),
		myVote = $bindable(),
		endpoint,
		signedIn,
		blocked = null,
		small = false
	}: {
		score: number;
		myVote: number | null;
		endpoint: string;
		signedIn: boolean;
		blocked?: string | null;
		small?: boolean;
	} = $props();

	let error = $state('');
	let busy = $state(false);

	async function vote(value: 1 | -1) {
		if (!signedIn) {
			await goto(`/login?next=${encodeURIComponent(page.url.pathname)}`);
			return;
		}
		if (blocked || busy) return;
		const before = { score, myVote };
		const next = myVote === value ? null : value;
		score = score - (myVote ?? 0) + (next ?? 0);
		myVote = next;
		busy = true;
		error = '';
		try {
			const res = await api<{ score: number; my_vote: number | null }>(
				fetch,
				endpoint,
				next === null ? { method: 'DELETE' } : { method: 'PUT', body: { value: next } }
			);
			score = res.score;
			myVote = res.my_vote;
		} catch (e) {
			score = before.score;
			myVote = before.myVote;
			error = message(e);
		} finally {
			busy = false;
		}
	}
</script>

<div class="votes" class:small title={error || blocked || undefined}>
	<button
		class="vote up"
		class:on={myVote === 1}
		aria-label="Upvote"
		aria-pressed={myVote === 1}
		disabled={!!blocked}
		onclick={() => vote(1)}
	>
		<svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 5 4 15h16z" /></svg>
	</button>
	<span class="score" class:up={myVote === 1} class:down={myVote === -1}>{compact(score)}</span>
	<button
		class="vote down"
		class:on={myVote === -1}
		aria-label="Downvote"
		aria-pressed={myVote === -1}
		disabled={!!blocked}
		onclick={() => vote(-1)}
	>
		<svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 19 4 9h16z" /></svg>
	</button>
	{#if error}<span class="visually-hidden" role="alert">{error}</span>{/if}
</div>

<style>
	.votes {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 2px;
	}
	.votes.small {
		flex-direction: row;
		gap: 4px;
	}
	.vote {
		width: 30px;
		height: 26px;
		border: 0;
		background: none;
		border-radius: 6px;
		color: var(--faint);
		display: grid;
		place-items: center;
	}
	.small .vote {
		width: 24px;
		height: 22px;
	}
	.vote:hover:not(:disabled) {
		background: var(--paper);
		color: var(--ink);
	}
	.vote:disabled {
		opacity: 0.35;
	}
	.vote.up.on {
		color: var(--ribbon);
	}
	.vote.down.on {
		color: var(--fountain);
	}
	.score {
		font-weight: 700;
		font-size: 14px;
		font-variant-numeric: tabular-nums;
		min-width: 2ch;
		text-align: center;
	}
	.score.up {
		color: var(--ribbon);
	}
	.score.down {
		color: var(--fountain);
	}
	@media (prefers-reduced-motion: no-preference) {
		.vote:active:not(:disabled) {
			transform: scale(0.9);
		}
	}
</style>
