<script lang="ts">
	import { goto } from '$app/navigation';
	import { api, apiOrNull, message } from '#lib/api.ts';
	import type { Place } from '#lib/types.ts';

	let { data } = $props();

	// svelte-ignore state_referenced_locally
	let slug = $state(data.place?.slug ?? data.places[0]?.slug ?? '');
	// svelte-ignore state_referenced_locally
	let place = $state<Place | null>(data.place);
	let title = $state('');
	let body = $state('');
	let tags = $state<string[]>([]);
	let error = $state('');
	let busy = $state(false);

	async function pickPlace() {
		tags = [];
		place = await apiOrNull<Place>(fetch, `/places/${slug}`);
	}

	function toggle(tag: string) {
		tags = tags.includes(tag) ? tags.filter((t) => t !== tag) : [...tags, tag].slice(0, 5);
	}

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = '';
		try {
			const res = await api<{ id: string }>(fetch, '/stories', {
				body: { place: slug, title, body, tags }
			});
			await goto(`/s/${res.id}`);
		} catch (err) {
			error = message(err);
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head><title>Start a story · StoryTime</title></svelte:head>

<main class="narrow">
	<div class="page-head">
		<div>
			<h1>Start a story</h1>
			<p>Write the opening. Others write what happens next, and votes decide each new part.</p>
		</div>
	</div>

	{#if data.me?.role === 'unconfirmed'}
		<p class="alert alert-info">Confirm your email first. <a class="link" href="/settings">Resend the link</a></p>
	{/if}

	<form class="panel panel-pad" onsubmit={submit}>
		{#if error}<p class="alert alert-error" role="alert">{error}</p>{/if}
		<div class="field">
			<label for="place">Place</label>
			<select id="place" bind:value={slug} onchange={pickPlace}>
				{#each data.places as p (p.slug)}<option value={p.slug}>{p.slug}</option>{/each}
			</select>
			{#if place}<span class="hint">{place.description}</span>{/if}
		</div>
		<div class="field">
			<label for="title">Title</label>
			<input id="title" type="text" bind:value={title} required maxlength="200" />
		</div>
		<div class="field">
			<label for="body">Opening</label>
			<textarea id="body" class="story-text" bind:value={body} required maxlength="10000" placeholder="Set the scene. End somewhere that invites a continuation."></textarea>
			<span class="hint">{body.length.toLocaleString()} / 10,000 characters</span>
		</div>
		{#if place?.tags.length}
			<div class="field">
				<span class="label">Tags</span>
				<div class="tag-pick">
					{#each place.tags as t (t.id)}
						<button type="button" class="chip" class:on={tags.includes(t.name)} aria-pressed={tags.includes(t.name)} onclick={() => toggle(t.name)}>{t.name}</button>
					{/each}
				</div>
			</div>
		{/if}
		{#if place?.require_approval}
			<p class="alert alert-info">Moderators in {place.slug} review new stories before they appear.</p>
		{/if}
		<button class="btn btn-primary" disabled={busy || data.me?.role === 'unconfirmed'}>Publish opening</button>
	</form>
</main>

<style>
	.tag-pick {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.chip {
		padding: 3px 10px;
		border-radius: 999px;
		border: 1px solid var(--rule);
		background: var(--leaf);
		font-size: 13px;
		color: var(--graphite);
	}
	.chip.on {
		background: var(--ink);
		border-color: var(--ink);
		color: var(--paper);
	}
	textarea.story-text {
		min-height: 220px;
	}
</style>
