<script lang="ts">
	import FeedList from '#lib/components/FeedList.svelte';
	import { api, message } from '#lib/api.ts';
	import { plural, timeAgo } from '#lib/format.ts';
	import type { Page, WrittenComment, WrittenPart } from '#lib/types.ts';

	let { data } = $props();
	const p = $derived(data.profile);
	const own = $derived(data.me?.username.toLowerCase() === p.username.toLowerCase());

	// Parts and comments paginate here; stories use FeedList.
	let parts = $state<WrittenPart[]>([]);
	let comments = $state<WrittenComment[]>([]);
	let next = $state<string | null>(null);
	let error = $state('');
	$effect.pre(() => {
		const l = data.list;
		parts = l.tab === 'snippets' ? (l.page as Page<WrittenPart>).items : [];
		comments = l.tab === 'comments' ? (l.page as Page<WrittenComment>).items : [];
		next = l.page.next;
	});

	async function more() {
		if (!next) return;
		try {
			if (data.list.tab === 'snippets') {
				const page = await api<Page<WrittenPart>>(fetch, `${data.list.path}?cursor=${next}`);
				parts = [...parts, ...page.items];
				next = page.next;
			} else {
				const page = await api<Page<WrittenComment>>(fetch, `${data.list.path}?cursor=${next}`);
				comments = [...comments, ...page.items];
				next = page.next;
			}
		} catch (e) {
			error = message(e);
		}
	}
</script>

<svelte:head><title>{p.username} · StoryTime</title></svelte:head>

<main>
	<div class="page-head">
		<span class="avatar big">{p.username.slice(0, 2).toUpperCase()}</span>
		<div>
			<h1>{p.username}</h1>
			<p>
				{p.is_admin ? 'Site admin. ' : ''}Writing since {new Date(p.created_at).toLocaleDateString(undefined, { month: 'long', year: 'numeric' })}
			</p>
		</div>
		{#if own}<div class="actions"><a class="btn" href="/settings">Settings</a></div>{/if}
	</div>

	<div class="stats">
		<div><b>{p.karma.toLocaleString()}</b><span>karma</span></div>
		<div><b>{p.stories}</b><span>{p.stories === 1 ? 'story started' : 'stories started'}</span></div>
		<div><b>{p.canon_parts}</b><span>{p.canon_parts === 1 ? 'part in canon' : 'parts in canon'}</span></div>
	</div>

	<div class="tabs" role="tablist">
		<a class="tab" class:on={data.list.tab === 'stories'} href="?">Stories</a>
		<a class="tab" class:on={data.list.tab === 'snippets'} href="?tab=snippets">Parts</a>
		<a class="tab" class:on={data.list.tab === 'comments'} href="?tab=comments">Comments</a>
	</div>

	{#if error}<p class="alert alert-error">{error}</p>{/if}

	{#if data.list.tab === 'stories'}
		{#key data.list.path}
			<FeedList initial={data.list.page as Page<import('#lib/types.ts').StoryCard>} path={data.list.path}>
				{#snippet empty()}
					<h2>No stories yet</h2>
					<p>{own ? 'Open a place and start your first one.' : `${p.username} hasn't started a story.`}</p>
				{/snippet}
			</FeedList>
		{/key}
	{:else if data.list.tab === 'snippets'}
		{#if parts.length}
			<ul class="panel list">
				{#each parts as w (w.id)}
					<li>
						<div class="meta">
							<a class="where" href="/p/{w.place}">{w.place}</a>
							<span>part {w.part} of <a class="link" href="/s/{w.story_id}">{w.story_title}</a></span>
							{#if w.is_canon}<span class="canon">canon</span>{/if}
							{#if w.is_final}<span class="canon">ending</span>{/if}
							<span>{timeAgo(w.created_at)}</span>
						</div>
						<p class="excerpt">{w.excerpt}</p>
						<div class="meta"><span>{plural(w.score, 'point')}</span><span>{plural(w.comments, 'comment')}</span></div>
					</li>
				{/each}
			</ul>
		{:else}
			<div class="panel empty"><h2>No parts yet</h2><p>Continuations show up here.</p></div>
		{/if}
	{:else if comments.length}
		<ul class="panel list">
			{#each comments as c (c.id)}
				<li>
					<div class="meta">
						<span>on <a class="link" href="/s/{c.story_id}">{c.story_title}</a></span>
						<span>{timeAgo(c.created_at)}</span>
						<span>{plural(c.score, 'point')}</span>
					</div>
					<p class="comment">{c.body}</p>
				</li>
			{/each}
		</ul>
	{:else}
		<div class="panel empty"><h2>No comments yet</h2></div>
	{/if}
	{#if next && data.list.tab !== 'stories'}<button class="more" onclick={more}>Show more</button>{/if}
</main>

<aside class="side">
	<div class="panel">
		<h3>Badges</h3>
		{#if p.badges.length}
			<ul class="badges">
				{#each p.badges as b (b.id)}
					<li title={b.description}>
						<span class="badge-icon" style:--c={b.color}><img src="/api/assets/badges/{b.image}" alt="" /></span>
						<span>{b.name}</span>
					</li>
				{/each}
			</ul>
		{:else}
			<p>No badges yet.{own ? ' ' : ''}{#if own}<a class="link" href="/shop">Visit the shop</a>{/if}</p>
		{/if}
	</div>
	{#if p.owned_places.length}
		<div class="panel">
			<h3>Runs</h3>
			<p>{#each p.owned_places as s, i (s)}{i ? ', ' : ''}<a class="link" href="/p/{s}">{s}</a>{/each}</p>
		</div>
	{/if}
</aside>

<style>
	.avatar.big {
		width: 56px;
		height: 56px;
		font-size: 20px;
		flex: none;
	}
	.stats {
		display: flex;
		gap: 28px;
		margin: 0 0 18px;
	}
	.stats div {
		display: flex;
		flex-direction: column;
	}
	.stats b {
		font-size: 22px;
		font-variant-numeric: tabular-nums;
	}
	.stats span {
		font-size: 13px;
		color: var(--graphite);
	}
	.list {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.list li {
		padding: 14px 18px;
	}
	.list li + li {
		border-top: 1px solid var(--rule);
	}
	.excerpt,
	.comment {
		margin: 6px 0;
		max-width: 68ch;
	}
	.excerpt {
		font-family: var(--serif);
		color: var(--graphite);
	}
	.canon {
		color: var(--ribbon);
		font-weight: 600;
	}
	.badges {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.badges li {
		display: flex;
		align-items: center;
		gap: 10px;
		font-size: 14px;
	}
	.badge-icon {
		width: 32px;
		height: 32px;
		border-radius: 8px;
		display: grid;
		place-items: center;
		background: color-mix(in srgb, var(--c) 18%, var(--leaf));
		border: 1px solid color-mix(in srgb, var(--c) 40%, var(--rule));
	}
	.badge-icon img {
		width: 22px;
		height: 22px;
	}
</style>
