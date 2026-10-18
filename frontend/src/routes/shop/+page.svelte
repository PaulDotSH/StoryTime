<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import { api, message } from '#lib/api.ts';

	let { data } = $props();

	let notice = $state<{ ok: boolean; text: string } | null>(null);
	let busy = $state<number | null>(null);

	async function buy(id: number, name: string) {
		busy = id;
		notice = null;
		try {
			await api(fetch, `/shop/badges/${id}/buy`, { method: 'POST' });
			notice = { ok: true, text: `${name} is yours. It now shows on your profile.` };
			await invalidateAll();
		} catch (e) {
			notice = { ok: false, text: message(e) };
		} finally {
			busy = null;
		}
	}
</script>

<svelte:head><title>Badge shop · StoryTime</title></svelte:head>

<main class="wide">
	<div class="page-head">
		<div>
			<h1>Badge shop</h1>
			<p>Spend PlotPoints on badges for your profile.</p>
		</div>
		{#if data.me}<div class="actions"><span class="balance">{data.me.plot_points.toLocaleString()} PlotPoints</span></div>{/if}
	</div>
	{#if notice}<p class="alert {notice.ok ? 'alert-ok' : 'alert-error'}" role="status">{notice.text}</p>{/if}

	<ul class="grid">
		{#each data.badges as b (b.id)}
			{@const owned = data.owned.includes(b.id)}
			<li class="panel">
				<span class="icon" style:--c={b.color}><img src="/api/assets/badges/{b.image}" alt="" /></span>
				<h2>{b.name}</h2>
				<p>{b.description}</p>
				<div class="buy">
					<span class="price">{b.price?.toLocaleString()} PP</span>
					{#if owned}
						<span class="owned">Owned</span>
					{:else if data.me}
						<button
							class="btn btn-small btn-primary"
							disabled={busy !== null || data.me.plot_points < (b.price ?? 0)}
							onclick={() => buy(b.id, b.name)}>Buy</button
						>
					{:else}
						<a class="btn btn-small" href="/login?next=/shop">Sign in to buy</a>
					{/if}
				</div>
			</li>
		{/each}
	</ul>
</main>

<style>
	.balance {
		font-weight: 700;
		color: var(--fountain);
	}
	.grid {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
		gap: 14px;
	}
	.grid li {
		padding: 18px;
		display: flex;
		flex-direction: column;
	}
	.icon {
		width: 52px;
		height: 52px;
		border-radius: 12px;
		display: grid;
		place-items: center;
		background: color-mix(in srgb, var(--c) 18%, var(--leaf));
		border: 1px solid color-mix(in srgb, var(--c) 40%, var(--rule));
	}
	.icon img {
		width: 34px;
		height: 34px;
	}
	h2 {
		margin: 12px 0 4px;
		font-size: 18px;
	}
	p {
		margin: 0 0 14px;
		color: var(--graphite);
		font-size: 14px;
		flex: 1;
	}
	.buy {
		display: flex;
		align-items: center;
		justify-content: space-between;
	}
	.price {
		font-weight: 700;
		font-variant-numeric: tabular-nums;
	}
	.owned {
		color: var(--ok);
		font-weight: 600;
		font-size: 14px;
	}
</style>
