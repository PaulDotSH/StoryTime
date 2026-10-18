import type { RequestHandler } from './$types';

// The browser only ever talks to this origin: /api/* is forwarded to the Rust backend with
// cookies intact, so there's no CORS and the session cookie stays first-party.
// In production a reverse proxy can route /api straight to the backend instead.
const BACKEND = process.env.BACKEND_URL ?? 'http://127.0.0.1:5431';

const HOP_BY_HOP = ['host', 'connection', 'keep-alive', 'transfer-encoding', 'upgrade', 'content-length'];

export const fallback: RequestHandler = async ({ request, params, url, getClientAddress }) => {
	const headers = new Headers(request.headers);
	for (const h of HOP_BY_HOP) headers.delete(h);
	headers.set('x-forwarded-for', getClientAddress());

	const hasBody = !['GET', 'HEAD'].includes(request.method);
	const res = await fetch(`${BACKEND}/${params.path}${url.search}`, {
		method: request.method,
		headers,
		body: hasBody ? await request.arrayBuffer() : undefined,
		redirect: 'manual'
	});

	// fetch already decompressed the body, so drop the encoding headers.
	const out = new Headers(res.headers);
	out.delete('content-encoding');
	out.delete('content-length');
	return new Response(res.body, { status: res.status, headers: out });
};
