/** Thin client for the Rust backend, reached through the same-origin `/api` proxy. */

export class ApiError extends Error {
	constructor(
		public status: number,
		message: string
	) {
		super(message);
	}
}

type Fetch = typeof fetch;

interface Options {
	method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';
	body?: unknown;
}

/**
 * `fetchFn` is the `fetch` from a load function (so SSR forwards cookies) or the global one.
 * Throws `ApiError` with the backend's user-facing message on failure.
 */
export async function api<T = void>(fetchFn: Fetch, path: string, opts: Options = {}): Promise<T> {
	const hasBody = opts.body !== undefined;
	const res = await fetchFn(`/api${path}`, {
		method: opts.method ?? (hasBody ? 'POST' : 'GET'),
		headers: hasBody ? { 'content-type': 'application/json' } : undefined,
		body: hasBody ? JSON.stringify(opts.body) : undefined
	});
	if (res.status === 204) return undefined as T;
	const data = await res.json().catch(() => null);
	if (!res.ok) {
		throw new ApiError(res.status, data?.error ?? `Something went wrong (${res.status}).`);
	}
	return data as T;
}

/** Same as `api`, but resolves to `null` for 401/404 instead of throwing. */
export async function apiOrNull<T>(fetchFn: Fetch, path: string): Promise<T | null> {
	try {
		return await api<T>(fetchFn, path);
	} catch (e) {
		if (e instanceof ApiError && (e.status === 401 || e.status === 404)) return null;
		throw e;
	}
}

export function message(e: unknown): string {
	return e instanceof Error ? e.message : 'Something went wrong.';
}
