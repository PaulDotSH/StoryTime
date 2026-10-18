const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** "just now", "9 minutes ago", "4 days ago", then a date. */
export function timeAgo(iso: string, now = Date.now()): string {
	const diff = now - new Date(iso).getTime();
	if (diff < MINUTE) return 'just now';
	if (diff < HOUR) return plural(Math.floor(diff / MINUTE), 'minute') + ' ago';
	if (diff < DAY) return plural(Math.floor(diff / HOUR), 'hour') + ' ago';
	if (diff < 30 * DAY) return plural(Math.floor(diff / DAY), 'day') + ' ago';
	return new Date(iso).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
}

/** "3h 12m", "41m", "under a minute"; `null` once the moment has passed. */
export function timeLeft(iso: string, now = Date.now()): string | null {
	const ms = new Date(iso).getTime() - now;
	if (ms <= 0) return null;
	if (ms < MINUTE) return 'under a minute';
	const h = Math.floor(ms / HOUR);
	const m = Math.floor((ms % HOUR) / MINUTE);
	return h > 0 ? `${h}h ${String(m).padStart(2, '0')}m` : `${m}m`;
}

export function plural(n: number, word: string, many = word + 's'): string {
	return `${n.toLocaleString()} ${n === 1 ? word : many}`;
}

export function compact(n: number): string {
	if (Math.abs(n) < 1000) return String(n);
	return (n / 1000).toFixed(Math.abs(n) < 10_000 ? 1 : 0).replace(/\.0$/, '') + 'k';
}

/** A stable colour for a place's letter glyph. */
export function placeColor(slug: string): string {
	const palette = ['#4c6b3c', '#2f5da8', '#6a3e8e', '#b07a12', '#a4243b', '#2d7c7c', '#8a4b2a', '#45507a'];
	let h = 0;
	for (const ch of slug) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
	return palette[h % palette.length];
}

/** Profile link for an author; none for deleted accounts (shown as "[deleted]"). */
export function profileHref(author: string | null): string | undefined {
	return author && author !== '[deleted]' ? `/u/${author}` : undefined;
}
