<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import Comments from '#lib/components/Comments.svelte';
	import PageTicks from '#lib/components/PageTicks.svelte';
	import RoundClock from '#lib/components/RoundClock.svelte';
	import StoryStatus from '#lib/components/StoryStatus.svelte';
	import VoteButtons from '#lib/components/VoteButtons.svelte';
	import { api, message } from '#lib/api.ts';
	import { clock } from '#lib/clock.svelte.ts';
	import { plural, timeAgo, timeLeft, profileHref } from '#lib/format.ts';
	import type { Page, Part } from '#lib/types.ts';
	import { PERMS } from '#lib/types.ts';

	let { data } = $props();

	const story = $derived(data.story);
	const me = $derived(data.me);
	const canWrite = $derived(!!me && me.role !== 'unconfirmed');
	const canModerate = $derived((data.myPerms & PERMS.REMOVE_CONTENT) !== 0);
	const open = $derived(story.status === 'open');
	const tip = $derived(story.canon[story.canon.length - 1]);
	const roundPart = $derived(story.round_part ?? 0);
	const endingAllowed = $derived(roundPart >= story.ending_allowed_from_part);
	const endingForced = $derived(roundPart >= story.max_parts);

	// Local, mutable copies so votes and edits update in place.
	let canon = $state<Part[]>([]);
	let candidates = $state<Part[]>([]);
	let next = $state<string | null>(null);
	$effect.pre(() => {
		canon = data.story.canon.map((p) => ({ ...p }));
		candidates = data.candidates.items.map((p) => ({ ...p }));
		next = data.candidates.next;
	});

	const mine = $derived(me ? candidates.find((c) => c.author === me.username) : undefined);
	const leadingId = $derived(candidates.length && candidates[0].score > 0 ? candidates[0].id : null);

	let openComments = $state<Record<string, boolean>>({});
	let editing = $state<string | null>(null);
	let editText = $state('');
	let error = $state('');

	// Composer
	let body = $state('');
	let isFinal = $state(false);
	let posting = $state(false);
	let posted = $state('');

	async function more() {
		if (!next) return;
		try {
			const page = await api<Page<Part>>(fetch, `/stories/${story.id}/candidates?cursor=${encodeURIComponent(next)}`);
			candidates = [...candidates, ...page.items];
			next = page.next;
		} catch (e) {
			error = message(e);
		}
	}

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		posting = true;
		error = '';
		try {
			const res = await api<{ pending: boolean }>(fetch, `/stories/${story.id}/continue`, {
				body: { body, is_final: isFinal || endingForced, expected_tip: tip.id }
			});
			body = '';
			isFinal = false;
			posted = res.pending
				? 'Posted. A moderator will review it before it joins the round.'
				: 'Posted. It’s in the running for the next part.';
			await invalidateAll();
		} catch (err) {
			error = message(err);
		} finally {
			posting = false;
		}
	}

	function startEdit(p: Part) {
		editing = p.id;
		editText = p.body;
	}

	async function saveEdit(p: Part) {
		try {
			await api(fetch, `/snippets/${p.id}`, { method: 'PATCH', body: { body: editText } });
			p.body = editText.trim();
			p.edited_at = new Date().toISOString();
			editing = null;
		} catch (e) {
			error = message(e);
		}
	}

	async function remove(p: Part, label: string) {
		if (!confirm(label)) return;
		try {
			await api(fetch, `/snippets/${p.id}`, { method: 'DELETE' });
			await invalidateAll();
		} catch (e) {
			error = message(e);
		}
	}

	function byline(p: Part, i: number) {
		if (i === 0) return 'opening';
		return `part ${i + 1}`;
	}
</script>

<svelte:head><title>{story.title} · StoryTime</title></svelte:head>

{#snippet partTools(p: Part, i: number, isCanon: boolean)}
	<div class="part-tools">
		<button onclick={() => (openComments[p.id] = !openComments[p.id])}>
			{openComments[p.id] ? 'Hide comments' : p.comments ? plural(p.comments, 'comment') : 'Comment'}
		</button>
		{#if me && p.author === me.username && !p.removed && ((!isCanon && open) || (i === 0 && open && story.canon.length === 1))}
			<button onclick={() => startEdit(p)}>Edit</button>
		{/if}
		{#if me && !isCanon && p.author === me.username && open}
			<button onclick={() => remove(p, 'Withdraw your continuation from this round?')}>Withdraw</button>
		{:else if canModerate && !p.removed}
			<button
				onclick={() =>
					remove(
						p,
						i === 0 && isCanon
							? 'Removing the opening removes the whole story. Continue?'
							: isCanon
								? 'Redact this canon part? The story keeps its shape.'
								: 'Remove this continuation from the round?'
					)}>Remove</button
			>
		{/if}
	</div>
	{#if openComments[p.id]}
		<Comments snippetId={p.id} {me} {canModerate} />
	{/if}
{/snippet}

{#snippet text(p: Part)}
	{#if editing === p.id}
		<textarea class="story-text" bind:value={editText} maxlength="10000"></textarea>
		<div class="edit-row">
			<button class="btn btn-small btn-primary" onclick={() => saveEdit(p)}>Save</button>
			<button class="btn btn-small" onclick={() => (editing = null)}>Cancel</button>
		</div>
	{:else}
		<p class="story-text-body" class:removed={p.removed}>{p.body}</p>
	{/if}
{/snippet}

<main>
	<header class="story-head">
		<div class="meta">
			<a class="where" href="/p/{story.place}">{story.place}</a>
			<span>started by <a href={profileHref(story.author)}>{story.author}</a></span>
			{#if story.created_at}<span>{timeAgo(story.created_at, clock.now)}</span>{/if}
			{#each story.tags as t (t)}<a class="tag" href="/p/{story.place}?tag={encodeURIComponent(t)}">{t}</a>{/each}
		</div>
		<h1>{story.title}</h1>
		<div class="meta">
			<PageTicks parts={story.canon.length} max={story.max_parts} status={story.status} />
			<StoryStatus status={story.status} parts={story.canon.length} nextCanonAt={story.next_canon_at} />
			<span>Story score {story.score}</span>
		</div>
	</header>

	{#if error}<p class="alert alert-error" role="alert">{error}</p>{/if}
	{#if story.status === 'pending'}
		<p class="alert alert-info">This story is waiting for a moderator. Only you and the place's moderators can see it.</p>
	{/if}

	<div class="spine">
		{#each canon as p, i (p.id)}
			<article class="part">
				<span class="node" aria-hidden="true">{i + 1}</span>
				<div class="part-by">
					<a href={profileHref(p.author)}><b>{p.author}</b></a>
					<span>{byline(p, i)}</span>
					{#if p.edited_at}<span>edited</span>{/if}
					{#if p.is_final}<span class="ending-note">The ending</span>{/if}
				</div>
				<div class="with-votes">
					{@render text(p)}
					{#if !p.removed}
						<VoteButtons
							small
							bind:score={p.score}
							bind:myVote={p.my_vote}
							endpoint="/snippets/{p.id}/vote"
							signedIn={!!me}
							blocked={me && p.author === me.username ? "You can't vote on your own writing." : null}
						/>
					{/if}
				</div>
				{@render partTools(p, i, true)}
			</article>
		{/each}
	</div>

	{#if open && story.next_canon_at}
		<section class="round" aria-labelledby="round-title">
			<span class="clock"><RoundClock until={story.next_canon_at} /></span>
			<div class="round-head">
				<h2 id="round-title">What happens next?</h2>
				<span class="left">
					Part {roundPart} is chosen in {timeLeft(story.next_canon_at, clock.now) ?? 'a moment'}
				</span>
				<p>
					The continuation with the most votes when the round closes becomes part {roundPart}. Vote
					for as many as you like{endingAllowed ? '; one marked as an ending will finish the story' : ''}.
				</p>
			</div>

			{#if candidates.length}
				<ol class="candidates">
					{#each candidates as c (c.id)}
						<li class="cand" class:leading={c.id === leadingId}>
							<VoteButtons
								bind:score={c.score}
								bind:myVote={c.my_vote}
								endpoint="/snippets/{c.id}/vote"
								signedIn={!!me}
								blocked={me && c.author === me.username ? "You can't vote on your own writing." : null}
							/>
							<div>
								<div class="part-by">
									<a href={profileHref(c.author)}><b>{c.author}</b></a>
									<span>{timeAgo(c.created_at, clock.now)}</span>
									{#if c.edited_at}<span>edited</span>{/if}
									{#if c.id === leadingId}<span class="lead-note">Leading</span>{/if}
									{#if c.is_final}<span class="ending-note">Proposed ending</span>{/if}
								</div>
								{@render text(c)}
								{@render partTools(c, roundPart - 1, false)}
							</div>
						</li>
					{/each}
				</ol>
				{#if next}<button class="more" onclick={more}>Show more continuations</button>{/if}
			{:else}
				<p class="no-cands">
					No continuations yet. If the round closes empty, the story ends here.
				</p>
			{/if}

			{#if posted}<p class="alert alert-ok">{posted}</p>{/if}
			{#if canWrite && !mine}
				<form class="composer" onsubmit={submit}>
					<label for="cont" class="part-by"><b>Write part {roundPart}</b><span>You can post one continuation per round.</span></label>
					<textarea id="cont" class="story-text" bind:value={body} maxlength="10000" required placeholder="Continue from where part {roundPart - 1} leaves off…"></textarea>
					<div class="composer-row">
						{#if endingForced}
							<span>This is the last part, so it will end the story.</span>
						{:else if endingAllowed}
							<label class="check"><input type="checkbox" bind:checked={isFinal} /> This is the ending</label>
						{/if}
						<span>{body.length.toLocaleString()} / 10,000 characters</span>
						<button class="btn btn-primary" disabled={posting || !body.trim()}>Post continuation</button>
					</div>
				</form>
			{:else if !me}
				<p class="no-cands"><a class="link" href="/login?next=/s/{story.id}">Sign in</a> to write a continuation or vote.</p>
			{:else if me.role === 'unconfirmed'}
				<p class="no-cands">Confirm your email to write a continuation.</p>
			{/if}
		</section>
	{:else if story.status === 'finished'}
		<p class="the-end">The end.</p>
	{:else if story.status === 'abandoned'}
		<p class="ended">This story stopped here: a round closed without any continuations.</p>
	{/if}
</main>

<aside class="side">
	<div class="panel">
		<h3>How rounds work</h3>
		<p>
			Each round lasts 24 hours. Anyone can write one continuation; the most-voted one becomes
			the next part. Stories run up to {story.max_parts} parts.
		</p>
		<p>{plural(story.comments, 'comment')} across {plural(story.canon.length, 'part')}.</p>
	</div>
	<div class="panel">
		<h3>From {story.place}</h3>
		<a class="btn" style="width:100%" href="/p/{story.place}">More stories in {story.place}</a>
	</div>
</aside>

<style>
	.story-head h1 {
		margin: 6px 0 8px;
		font-size: 36px;
		line-height: 1.12;
		letter-spacing: -0.02em;
		max-width: 22ch;
	}
	.story-head .meta {
		font-size: 14px;
	}
	.spine {
		position: relative;
		padding-left: 44px;
		margin-top: 24px;
	}
	.spine::before {
		content: '';
		position: absolute;
		left: 15px;
		top: 10px;
		bottom: 0;
		width: 2px;
		background: var(--ribbon);
		border-radius: 2px;
	}
	.part {
		position: relative;
		padding-bottom: 26px;
	}
	.node {
		position: absolute;
		left: -44px;
		top: 2px;
		width: 32px;
		height: 32px;
		border-radius: 50%;
		background: var(--leaf);
		border: 2px solid var(--ribbon);
		color: var(--ribbon);
		display: grid;
		place-items: center;
		font-weight: 700;
		font-size: 13px;
		font-variant-numeric: tabular-nums;
	}
	.with-votes {
		display: flex;
		align-items: flex-start;
		gap: 16px;
	}
	.with-votes :global(.votes.small) {
		flex-direction: column;
		margin-top: 2px;
	}
	.removed {
		color: var(--faint);
		font-style: italic;
	}
	.edit-row {
		display: flex;
		gap: 8px;
		margin-top: 8px;
	}
	.round {
		position: relative;
		padding-left: 44px;
	}
	.round::before {
		content: '';
		position: absolute;
		left: 15px;
		top: -6px;
		height: 38px;
		width: 2px;
		background: repeating-linear-gradient(var(--fountain) 0 5px, transparent 5px 10px);
	}
	.clock {
		position: absolute;
		left: -2px;
		top: 26px;
	}
	.round-head {
		padding-top: 28px;
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 6px 14px;
	}
	.round-head h2 {
		margin: 0;
		font-size: 24px;
	}
	.round-head .left {
		color: var(--fountain);
		font-weight: 600;
		font-variant-numeric: tabular-nums;
	}
	.round-head p {
		flex-basis: 100%;
		margin: 2px 0 0;
		color: var(--graphite);
		font-size: 14px;
	}
	.candidates {
		list-style: none;
		margin: 16px 0 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.cand {
		position: relative;
		display: grid;
		grid-template-columns: 44px minmax(0, 1fr);
		gap: 10px;
		padding: 14px 16px 14px 8px;
		background: var(--leaf);
		border: 1px solid var(--rule);
		border-radius: var(--r-panel);
	}
	.cand::before {
		content: '';
		position: absolute;
		left: -30px;
		top: 28px;
		width: 30px;
		height: 2px;
		background: var(--rule);
	}
	.cand.leading {
		border-color: color-mix(in srgb, var(--fountain) 55%, var(--rule));
		box-shadow: 0 0 0 3px var(--fountain-wash);
	}
	.cand.leading::before {
		background: var(--fountain);
	}
	.cand :global(.story-text-body) {
		font-size: 16.5px;
		line-height: 1.65;
	}
	.cand .part-by {
		margin-top: 0;
	}
	.lead-note {
		font-size: 12.5px;
		font-weight: 600;
		color: var(--fountain);
	}
	.ending-note {
		font-size: 12.5px;
		font-weight: 600;
		color: var(--ribbon);
	}
	.no-cands {
		color: var(--graphite);
		margin: 16px 0 0;
	}
	.composer {
		margin-top: 18px;
		padding: 14px;
		background: var(--leaf);
		border: 1px solid var(--rule);
		border-radius: var(--r-panel);
	}
	.composer-row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px 16px;
		margin-top: 10px;
		font-size: 13.5px;
		color: var(--graphite);
	}
	.composer-row .btn {
		margin-left: auto;
	}
	.the-end {
		margin: 8px 0 0 44px;
		font-family: var(--serif);
		font-style: italic;
		font-size: 20px;
		color: var(--ribbon);
	}
	.ended {
		margin: 8px 0 0 44px;
		color: var(--graphite);
	}
	@media (max-width: 760px) {
		.story-head h1 {
			font-size: 28px;
		}
		.spine,
		.round {
			padding-left: 34px;
		}
		.spine::before,
		.round::before {
			left: 11px;
		}
		.node {
			left: -34px;
			width: 24px;
			height: 24px;
			font-size: 11px;
		}
		.clock {
			left: -6px;
		}
		.cand::before {
			left: -22px;
			width: 22px;
		}
		.with-votes {
			flex-direction: column;
			gap: 6px;
		}
		.with-votes :global(.votes.small) {
			flex-direction: row;
		}
		.the-end,
		.ended {
			margin-left: 34px;
		}
	}
</style>
