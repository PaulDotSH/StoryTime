<script>
	import { navigating } from '$app/state';
	import Nav from './Nav.svelte';
	import PreloadingIndicator from './PreloadingIndicator.svelte';
</script>

{#if navigating.to}
	<PreloadingIndicator />
{/if}

<Nav />

<main>
	<slot />
</main>
