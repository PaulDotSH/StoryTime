<script lang="ts">
	import '../app.css';
	import Topbar from '#lib/components/Topbar.svelte';
	import NavRail from '#lib/components/NavRail.svelte';

	let { data, children } = $props();
</script>

<Topbar me={data.me} unread={data.unread} />
<div class="shell">
	<NavRail places={data.places} me={data.me} />
	{@render children()}
</div>
