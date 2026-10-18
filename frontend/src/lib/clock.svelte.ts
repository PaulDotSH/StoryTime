import { browser } from '$app/env';

/** One shared ticking clock for every countdown on the page (updates every 15s). */
export const clock = $state({ now: Date.now() });

if (browser) {
	setInterval(() => (clock.now = Date.now()), 15_000);
}
