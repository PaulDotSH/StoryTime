<script lang="ts">
	import { onMount } from 'svelte';
	import { invalidate } from '$app/navigation';
	import { api, message } from '#lib/api.ts';
	import { timeAgo } from '#lib/format.ts';
	import type { Notification, Page } from '#lib/types.ts';

	let { data } = $props();

	// svelte-ignore state_referenced_locally
	let items = $state(data.inbox.items);
	// svelte-ignore state_referenced_locally
	let next = $state(data.inbox.next);
	let error = $state('');

	// Opening the inbox marks everything read (the list still highlights what was new).
	onMount(async () => {
		if (items.some((n) => !n.read_at)) {
			await api(fetch, '/notifications/read', { body: { all: true } });
			await invalidate('app:session');
		}
	});

	async function more() {
		if (next === null) return;
		try {
			const page = await api<Page<Notification, number>>(fetch, `/notifications?before=${next}`);
			items = [...items, ...page.items];
			next = page.next;
		} catch (e) {
			error = message(e);
		}
	}

	const s = (v: unknown) => (typeof v === 'string' ? v : '');

	function describe(n: Notification): { text: string; href: string } {
		const d = n.data;
		const story = `/s/${s(d.story)}`;
		const title = `“${s(d.title)}”`;
		switch (n.kind) {
			case 'comment_reply':
				return { text: `${s(d.by)} replied to your comment: ${s(d.excerpt)}`, href: story };
			case 'snippet_comment':
				return { text: `${s(d.by)} commented on your writing: ${s(d.excerpt)}`, href: story };
			case 'snippet_canon':
				return { text: `Your continuation won and became part ${d.part} of ${title}.`, href: story };
			case 'story_finished':
				return d.abandoned
					? { text: `${title} ended: a round closed without continuations.`, href: story }
					: { text: `${title} is finished. Read it from the start.`, href: story };
			case 'place_transferred':
				return { text: `${s(d.from)} handed ${s(d.place)} over to you. You own it now.`, href: `/p/${s(d.place)}` };
			case 'badge_earned':
				return { text: `You earned the ${s(d.name)} badge.`, href: `/u/${data.me?.username}` };
			case 'post_approved':
				return { text: `Your post in ${title} was approved.`, href: story };
			case 'post_rejected':
				return {
					text: `Your post in ${title} was turned down${d.reason ? `: ${s(d.reason)}` : '.'}`,
					href: story
				};
			case 'content_removed':
				return {
					text: `A moderator removed something you wrote${d.reason ? `: ${s(d.reason)}` : '.'}`,
					href: story
				};
			case 'moderator_added':
				return { text: `You're now a moderator of ${s(d.place)}.`, href: `/p/${s(d.place)}/mod` };
			case 'place_banned':
				return {
					text: `You've been banned from ${s(d.place)}${d.until ? ` until ${new Date(s(d.until)).toLocaleDateString()}` : ''}${d.reason ? `: ${s(d.reason)}` : '.'}`,
					href: `/p/${s(d.place)}`
				};
			case 'plot_points_bought':
				return { text: `${Number(d.points).toLocaleString()} PlotPoints were added to your balance.`, href: '/shop' };
			case 'refund_flagged':
				return {
					text: `A refund for ${s(d.username)} covered ${Number(d.points).toLocaleString()} PlotPoints they had already spent. Their balance was left as it is.`,
					href: `/u/${s(d.username)}`
				};
		}
	}
</script>

<svelte:head><title>Notifications · StoryTime</title></svelte:head>

<main class="narrow">
	<div class="page-head"><h1>Notifications</h1></div>
	{#if error}<p class="alert alert-error">{error}</p>{/if}
	{#if items.length}
		<ul class="panel inbox">
			{#each items as n (n.id)}
				{@const d = describe(n)}
				<li class:unread={!n.read_at}>
					<a href={d.href}>
						<span class="text">{d.text}</span>
						<span class="when">{timeAgo(n.created_at)}</span>
					</a>
				</li>
			{/each}
		</ul>
		{#if next !== null}<button class="more" onclick={more}>Show older</button>{/if}
	{:else}
		<div class="panel empty">
			<h2>Nothing yet</h2>
			<p>Replies, wins and story endings will show up here.</p>
		</div>
	{/if}
</main>

<style>
	.inbox {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.inbox li + li {
		border-top: 1px solid var(--rule);
	}
	.inbox a {
		display: flex;
		justify-content: space-between;
		gap: 16px;
		padding: 14px 18px;
	}
	.inbox a:hover {
		background: color-mix(in srgb, var(--paper) 45%, var(--leaf));
	}
	.unread {
		box-shadow: inset 3px 0 0 var(--ribbon);
	}
	.unread .text {
		font-weight: 600;
	}
	.when {
		color: var(--faint);
		font-size: 13px;
		white-space: nowrap;
	}
</style>
