<script lang="ts">
	import { goto, invalidate } from '$app/navigation';
	import { page } from '$app/state';
	import { api } from '#lib/api.ts';
	import type { Me } from '#lib/types.ts';
	import Logo from './Logo.svelte';

	let { me, unread }: { me: Me | null; unread: number } = $props();
	let menuOpen = $state(false);

	const startHref = $derived.by(() => {
		const slug = page.params.slug;
		return slug ? `/new?place=${slug}` : '/new';
	});

	async function logout() {
		menuOpen = false;
		await api(fetch, '/auth/logout', { method: 'POST' });
		await invalidate('app:session');
		await goto('/');
	}
</script>

<svelte:window onclick={() => (menuOpen = false)} />

<header class="topbar">
	<div class="topbar-inner">
		<a class="brand" href="/"><Logo /> StoryTime</a>
		<div class="topbar-actions">
			{#if me}
				<a class="btn btn-primary" href={startHref} aria-label="Start a story">
					<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
					<span class="hide-mobile">Start a story</span>
				</a>
				<a class="icon-btn" href="/notifications" aria-label={unread ? `Notifications, ${unread} unread` : 'Notifications'}>
					<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M6 16V11a6 6 0 1 1 12 0v5l1.5 2h-15L6 16Z" /><path d="M10 20a2 2 0 0 0 4 0" /></svg>
					{#if unread}<span class="badge-count">{unread > 99 ? '99+' : unread}</span>{/if}
				</a>
				<div class="menu-wrap">
					<button
						class="avatar"
						aria-label="Account menu"
						aria-expanded={menuOpen}
						onclick={(e) => {
							e.stopPropagation();
							menuOpen = !menuOpen;
						}}>{me.username.slice(0, 2).toUpperCase()}</button
					>
					{#if menuOpen}
						<div class="menu panel" role="menu">
							<div class="menu-head">
								<b>{me.username}</b>
								<span>{me.karma.toLocaleString()} karma</span>
								<span>{me.plot_points.toLocaleString()} PlotPoints</span>
							</div>
							<a role="menuitem" href="/u/{me.username}">Your profile</a>
							<a role="menuitem" href="/settings">Settings</a>
							<a role="menuitem" href="/shop">Badge shop</a>
							<button role="menuitem" onclick={logout}>Sign out</button>
						</div>
					{/if}
				</div>
			{:else}
				<a class="btn btn-ghost" href="/login">Sign in</a>
				<a class="btn btn-primary" href="/register">Join</a>
			{/if}
		</div>
	</div>
	{#if me && me.role === 'unconfirmed'}
		<div class="confirm-bar">
			Confirm your email to start writing and voting. <a class="link" href="/settings">Resend the link</a>
		</div>
	{/if}
</header>

<style>
	.menu-wrap {
		position: relative;
	}
	.menu {
		position: absolute;
		right: 0;
		top: 42px;
		min-width: 220px;
		padding: 6px;
		display: flex;
		flex-direction: column;
		box-shadow: 0 8px 24px rgb(0 0 0 / 0.12);
	}
	.menu-head {
		display: flex;
		flex-direction: column;
		padding: 8px 10px 10px;
		border-bottom: 1px solid var(--rule);
		margin-bottom: 4px;
	}
	.menu-head span {
		font-size: 13px;
		color: var(--graphite);
	}
	.menu a,
	.menu button {
		text-align: left;
		padding: 8px 10px;
		border-radius: var(--r-control);
		border: 0;
		background: none;
		font-weight: 500;
	}
	.menu a:hover,
	.menu button:hover {
		background: var(--paper);
	}
	.confirm-bar {
		text-align: center;
		font-size: 14px;
		padding: 6px 16px;
		background: var(--fountain-wash);
		border-top: 1px solid var(--rule);
	}
</style>
