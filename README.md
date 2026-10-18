# StoryTime

A collaborative, reddit-like story-writing platform. Someone opens a story in a place, and others write competing continuations. Every 24 hours the top-voted continuation becomes canon and the next round starts from it.

The plan, the database design and the open work live in [markdown-vault/Implementation-Plan.md](markdown-vault/Implementation-Plan.md). Running it in production (topology, settings, backups, monitoring, load-test results) is covered in [markdown-vault/Operations.md](markdown-vault/Operations.md). The frontend direction is in [design/mockup.html](design/mockup.html).

## Backend

Rust, axum 0.8, diesel + diesel-async, PostgreSQL 18.

1. Install PostgreSQL 18 natively and create a role with `CREATEDB` plus a database it owns:
   ```
   CREATE ROLE storytime LOGIN PASSWORD '...' CREATEDB;
   CREATE DATABASE storytime_dev OWNER storytime;
   ```
2. `cp .env.example .env`, then set `DATABASE_URL`. Leave `SMTP_HOST` empty to have emails, including confirmation links, written to the log instead of sent.
3. `cargo run`. Migrations in `migrations/` are applied on startup.

`docker-compose.yml` (Postgres 18 + Mailpit) is optional, for machines that have Docker. Nothing depends on it.

The server listens on `BIND_ADDR` (default `127.0.0.1:5431`).

To make your account a site admin (after registering): `cargo run -- make-admin <username>`.

### Schema changes

Add a migration with the [diesel CLI](https://diesel.rs/guides/getting-started) (`cargo install diesel_cli --no-default-features --features postgres`). Then regenerate the typed schema:

```
diesel migration generate <name>
diesel migration run
diesel print-schema > src/db/schema.rs
```

### Tests

`cargo test` needs `DATABASE_URL` to point at a role with `CREATEDB`. Each test creates and drops its own database.

## Frontend

SvelteKit 3 / Svelte 5 with adapter-node, in `frontend/`. The design follows [design/mockup.html](design/mockup.html).

```
cd frontend
pnpm install
pnpm dev        # http://localhost:5173, backend expected on BACKEND_URL (default http://127.0.0.1:5431)
pnpm check      # type-check
pnpm build && node build   # production server (set ORIGIN and PORT)
```

The browser only talks to the frontend's origin: `/api/*` is proxied to the backend with cookies intact, so there's no CORS and the session cookie stays first-party. In production a reverse proxy can route `/api` straight to the backend instead.

Kit 3 notes: config lives in `vite.config.ts` (`sveltekit({ adapter })`), and shared code is imported as `#lib/...` (package.json `imports`), with explicit `.ts` extensions for TypeScript modules.

### Demo data

With the backend running (`RUN_WORKER=true`) and an admin account (`cargo run -- make-admin <you>`):

```
python scripts/seed_demo.py --admin <you> --admin-password <password>
```

It creates 8 demo writers (password `correct horse battery`) and 7 stories at different stages.
