# StoryTime: Operations

How to run StoryTime in production, keep its data safe, and know when it's struggling. Written 2026-10-18 alongside Phase 7.

## Topology

```
browser ──HTTPS──> reverse proxy (TLS) ──> SvelteKit node server (frontend/, :3000)
                                               │  /api/* proxied, X-Forwarded-For overwritten
                                               ▼
                                          Rust backend (:5431, loopback only) ──> PostgreSQL 18
```

- **Keep the backend off the public network.** With `TRUST_PROXY=true` it identifies clients by `X-Forwarded-For`, which is only safe because the frontend proxy overwrites that header. If the backend must be reachable directly, set `TRUST_PROXY=false`.
- The reverse proxy can route `/api/*` straight to the backend to skip one hop. It must then **overwrite** `X-Forwarded-For` (nginx: `proxy_set_header X-Forwarded-For $remote_addr;`, not `$proxy_add_x_forwarded_for`).
- **Run several backend instances** behind the proxy. They're stateless apart from the per-instance session cache and rate-limit buckets. The round-closing worker uses `SKIP LOCKED`, so every instance can run it (`RUN_WORKER=true`) without double-processing.
- **Frontend settings:** `ORIGIN=https://your.domain`, `PORT`, `BACKEND_URL`. **Backend settings:** `COOKIE_SECURE=true` and `PUBLIC_ORIGIN=https://your.domain` once behind HTTPS.

## Backend settings that matter in production

| Variable | Default | Notes |
|---|---|---|
| `DATABASE_POOL_SIZE` | 16 | Per instance. Keep `instances × pool` under Postgres `max_connections` minus headroom; add PgBouncer (transaction mode, ≥1.21, `max_prepared_statements` > 0) past ~3 instances. |
| `STATEMENT_TIMEOUT_MS` | 5000 | Server-side cap on any statement from the pool. Migrations run on a separate connection without it. |
| `SLOW_QUERY_MS` | 100 | Statements slower than this are logged as `slow query` with their SQL (bind values are never logged). |
| `RATE_LIMIT` | true | Per client: auth endpoints get 10 requests at once, then 1 per 6s. Everything gets 100 at once, then 10/s. |
| `TRUST_PROXY` | false | See topology. |
| `ROUND_MINUTES` | 1440 | Round length. |
| `RUN_WORKER` | true | Closes rounds every 15s, refreshes hot ranks every 5 min, purges expired rows hourly. |

The pool fails fast: a request that can't get a connection within 5s returns an error instead of queueing forever.

Validated sessions are cached in-process for 30s. Logout, bans, role changes, password and email changes invalidate the cache immediately on the instance that handled them. Other instances can trust a revoked session for up to 30s; shorten `SESSION_CACHE_TTL` in `src/auth.rs` if that matters more than the saved queries.

## Backups

**Minimum (small deployments):** a nightly logical dump, kept off the machine.

```bash
pg_dump --format=custom --no-owner "$DATABASE_URL" > storytime-$(date +%F).dump
# restore into an empty database:
pg_restore --no-owner --dbname "$RESTORE_URL" storytime-YYYY-MM-DD.dump
```

**Recommended:** continuous WAL archiving with [WAL-G](https://github.com/wal-g/wal-g) (or pgBackRest) to object storage. This gives point-in-time recovery, e.g. back to one minute before a bad migration or an accidental delete:

1. Set `archive_mode = on` and `archive_command = 'wal-g wal-push %p'` in `postgresql.conf`, plus WAL-G storage credentials in the environment.
2. Take a base backup nightly: `wal-g backup-push $PGDATA`.
3. Retention: `wal-g delete retain FULL 7 --confirm` (keeps 7 days).
4. **Test restores monthly.** Restore into a scratch instance with `wal-g backup-fetch` plus `recovery_target_time`, then run `cargo test`-style sanity queries (row counts, latest story). A backup that's never been restored isn't a backup.

Managed Postgres (Neon, RDS, Cloud SQL, Supabase…) does this for you. Check that PITR is enabled and how far back it goes.

## Monitoring

- **Liveness:** `GET /health` returns 204 when the backend can reach the database. Point the load balancer and uptime checks at it.
- **Slow queries:** grep backend logs for `slow query`. During the Phase 7 load test the only ones were vote upserts in a deliberately pathological test (64 writers flipping one vote).
- **Query statistics:** enable `pg_stat_statements` (`shared_preload_libraries = 'pg_stat_statements'`, then `CREATE EXTENSION pg_stat_statements;`). The bundled `docker-compose.yml` already preloads it. Review weekly:
  ```sql
  SELECT calls, round(mean_exec_time::numeric, 2) AS mean_ms, round(total_exec_time::numeric) AS total_ms,
         left(query, 120) AS query
  FROM pg_stat_statements ORDER BY total_exec_time DESC LIMIT 20;
  ```
- **Things to alert on:**
  - pool wait timeouts in backend logs ("db pool");
  - lock waits on `snippets`, `users` or `stories` (`pg_stat_activity.wait_event_type = 'Lock'`). These mean vote hot rows need the batched-delta design from the plan (§3, scaling step 5);
  - stories overdue for closing: `SELECT count(*) FROM stories WHERE status = 0 AND next_canon_at < now() - interval '2 minutes'` should be 0. Anything else means the worker isn't running.
- **Partial indexes and diesel:** feed and candidate queries rely on partial indexes whose predicates are written as SQL literals (`src/stories.rs`). Any new query on `stories.status`, `snippets.status` or `snippets.is_canon` should use those helpers; a bound parameter silently falls back to a sequential scan in generic plans.

## Load test results (Phase 7)

These were measured on the developer machine (24 threads, Postgres 18 on the same box), with a release build and the backend hit directly, using `oha`. Each scenario ran 12–15s at 64 connections against 200k stories and 878k snippets.

| Scenario | Throughput | p50 | p99 |
|---|---|---|---|
| Global hot feed (4 queries per page) | 7,800 req/s | 8.0 ms | 10.4 ms |
| Place feed, 3,000 rows deep (cursor) | 8,600 req/s | 7.4 ms | 8.5 ms |
| Story view (anonymous) | 13,000 req/s | 4.9 ms | 5.8 ms |
| Story view (signed in) | 11,500 req/s | 5.5 ms | 6.6 ms |
| Round candidates | 18,900 req/s | 3.4 ms | 4.5 ms |
| `GET /me` (session cache hit) | 32,700 req/s | 1.9 ms | 3.2 ms |
| Vote flips on a single snippet (worst case, 64 writers) | 3,100 writes/s | 17 ms | 73 ms |

- Deep pagination costs the same as page one, because keyset cursors use the index.
- Under 8,000+ concurrent vote flips per second on one snippet, the change in snippet score, the change in the vote sum and the change in author karma stayed identical, so the triggers are race-free.
- To reproduce: load [`scripts/bench_seed.sql`](../scripts/bench_seed.sql) into an empty migrated database (it also creates sessions with tokens `bench-<user id>`), start a release build against it with `RATE_LIMIT=false`, and run `oha -z 15s -c 64 http://127.0.0.1:<port>/feed?sort=hot`.

## Security checklist

- [x] Session tokens: 256-bit random, only SHA-256 stored, HttpOnly + SameSite=Lax (+ Secure behind HTTPS)
- [x] Passwords: Argon2id (19 MiB, t=2), hashed off the async runtime, timing-equalized login
- [x] No account enumeration on login or password reset
- [x] Rate limits on auth endpoints and globally
- [x] CSP with script nonces (frontend), `nosniff`, `Referrer-Policy`, `Permissions-Policy`, HSTS on HTTPS
- [x] CSRF: the session cookie is SameSite=Lax, and the API only accepts JSON bodies, which need a CORS preflight that only `PUBLIC_ORIGIN` passes
- [x] Statement timeout, pool wait timeout, request body limit (64 KiB), request timeout (10s)
- [ ] Stripe webhooks: verify signatures (design in the plan) before taking real payments
- [x] Data export (GDPR): `GET /me/export` downloads everything stored about the user as JSON (profile, email, stories, parts, comments, votes, badges, PlotPoints ledger, notifications, owned places)
- [x] Account deletion (GDPR): `DELETE /me {password}` anonymizes instead of deleting, see below

### Account deletion

`DELETE /me {password}` runs in one transaction (`src/routes/account.rs`):

- The `users` row stays so stories keep their shape: username becomes `deleted_<id>` (registration rejects the `deleted_` prefix), email becomes `deleted-<id>@deleted.invalid`, `pw_hash = '!'` (can never match), role back to unconfirmed, `deleted_at` set. The API shows authors through the virtual column `users.display_name`, which is `[deleted]` once `deleted_at` is set. Profiles of deleted users are 404.
- Deleted: sessions, email tokens, notifications, snippet and comment votes (row by row, so the vote triggers take them back out of scores and karma), moderator roles, place bans, badges. Other users' notifications that name them (`by`, `from`) are rewritten to `[deleted]`, and `notify()` skips deleted accounts.
- Kept: their stories, parts and comments (credited to `[deleted]`), the karma earned from other people's votes on that writing, and the PlotPoints ledger (purchase records).
- **Owned places are transferred to the `storytime` system account** instead of blocking the deletion: a user can always leave, and the place keeps working. A site admin can hand it to a new owner afterwards (`POST /places/{slug}/transfer`).
- Cached sessions are dropped (`state.sessions.forget_user`) and the response clears the cookie, so every device is signed out at once.
