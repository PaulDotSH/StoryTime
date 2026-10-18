<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import { api, message } from '#lib/api.ts';

	let { data } = $props();

	let notice = $state<{ ok: boolean; text: string } | null>(null);
	let busy = $state<number | null>(null);
	let checkingOut = $state<string | null>(null);

	const money = $derived(
		new Intl.NumberFormat(undefined, { style: 'currency', currency: data.packs.currency.toUpperCase() })
	);

	// Points are credited by Stripe's webhook, not by this page; it only hands the browser over.
	async function checkout(pack: string) {
		checkingOut = pack;
		notice = null;
		try {
			const { url } = await api<{ url: string }>(fetch, '/shop/plot-points/checkout', { body: { pack } });
			window.location.assign(url);
		} catch (e) {
			notice = { ok: false, text: message(e) };
			checkingOut = null;
		}
	}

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

<svelte:head><title>Shop · StoryTime</title></svelte:head>

<main class="wide">
	<div class="page-head">
		<div>
			<h1>Shop</h1>
			<p>{data.packs.enabled ? "Buy PlotPoints and spend them on badges for your profile." : "Spend PlotPoints on badges for your profile."}</p>
		</div>
		{#if data.me}<div class="actions"><span class="balance">{data.me.plot_points.toLocaleString()} PlotPoints</span></div>{/if}
	</div>
	{#if notice}<p class="alert {notice.ok ? 'alert-ok' : 'alert-error'}" role="status">{notice.text}</p>{/if}

	{#if data.packs.enabled}
		<section class="packs" aria-labelledby="buy-pp">
			<h2 id="buy-pp">Buy PlotPoints</h2>
			<p class="lede">Paid securely through Stripe. Points land in your balance as soon as the payment clears.</p>
			<ul>
				{#each data.packs.packs as p (p.id)}
					<li class="panel">
						<span class="points">{p.points.toLocaleString()} <small>PP</small></span>
						<span class="cost">{money.format(p.price / 100)}</span>
						{#if data.me}
							<button
								class="btn btn-small btn-primary"
								disabled={checkingOut !== null}
								onclick={() => checkout(p.id)}>{checkingOut === p.id ? 'Opening checkout…' : 'Buy'}</button
							>
						{:else}
							<a class="btn btn-small" href="/login?next=/shop">Sign in to buy</a>
						{/if}
					</li>
				{/each}
			</ul>
		</section>
		<h2 class="section">Badges</h2>
	{/if}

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
	.packs {
		margin-bottom: 28px;
	}
	.packs h2,
	.section {
		margin: 0 0 4px;
		font-size: 20px;
	}
	.section {
		margin-bottom: 12px;
	}
	.lede {
		margin: 0 0 12px;
		color: var(--graphite);
		font-size: 14px;
	}
	.packs ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
		gap: 14px;
	}
	.packs li {
		padding: 16px 18px;
		display: flex;
		flex-direction: column;
		gap: 6px;
		align-items: flex-start;
	}
	.points {
		font-family: var(--serif);
		font-size: 24px;
		font-weight: 700;
		font-variant-numeric: tabular-nums;
	}
	.points small {
		font-size: 14px;
		color: var(--graphite);
	}
	.cost {
		color: var(--graphite);
		font-variant-numeric: tabular-nums;
		margin-bottom: 6px;
	}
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
