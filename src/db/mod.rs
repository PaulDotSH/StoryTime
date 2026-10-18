pub mod models;
pub mod schema;

use std::time::{Duration, Instant};

use diesel::ConnectionError;
use diesel::connection::{Instrumentation, InstrumentationEvent};
use diesel_async::pooled_connection::deadpool::{Object, Pool};
use diesel_async::pooled_connection::{AsyncDieselConnectionManager, ManagerConfig};
use diesel_async::{
    AsyncConnection, AsyncMigrationHarness, AsyncPgConnection, SimpleAsyncConnection,
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

pub type DbPool = Pool<AsyncPgConnection>;
pub type DbConn = Object<AsyncPgConnection>;

#[diesel::declare_sql_function]
extern "SQL" {
    /// SQL `lower()`; matches the `lower(username)` / `lower(email)` unique indexes.
    fn lower(x: diesel::sql_types::Text) -> diesel::sql_types::Text;
}

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations");

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Pool limits. Requests fail fast (503-style error) instead of queueing forever.
#[derive(Clone, Copy, Debug)]
pub struct PoolSettings {
    pub size: usize,
    /// How long a request waits for a free connection.
    pub wait_timeout: Duration,
    /// Server-side cap on any single statement.
    pub statement_timeout: Duration,
    /// Queries slower than this are logged (SQL only, never bind values).
    pub slow_query: Duration,
}

impl PoolSettings {
    pub fn new(size: usize) -> Self {
        Self {
            size,
            wait_timeout: Duration::from_secs(5),
            statement_timeout: Duration::from_secs(5),
            slow_query: Duration::from_millis(100),
        }
    }
}

pub fn pool(database_url: &str, settings: PoolSettings) -> Result<DbPool, BoxError> {
    let mut config = ManagerConfig::<AsyncPgConnection>::default();
    config.custom_setup = Box::new(move |url| {
        let url = url.to_owned();
        Box::pin(async move {
            let mut conn = AsyncPgConnection::establish(&url).await?;
            conn.batch_execute(&format!(
                "SET statement_timeout = {}; SET idle_in_transaction_session_timeout = 10000;",
                settings.statement_timeout.as_millis()
            ))
            .await
            .map_err(ConnectionError::CouldntSetupConfiguration)?;
            conn.set_instrumentation(SlowQueryLog::new(settings.slow_query));
            Ok(conn)
        })
    });
    let manager =
        AsyncDieselConnectionManager::<AsyncPgConnection>::new_with_config(database_url, config);
    Ok(Pool::builder(manager)
        .max_size(settings.size)
        .wait_timeout(Some(settings.wait_timeout))
        .create_timeout(Some(Duration::from_secs(5)))
        .runtime(deadpool::Runtime::Tokio1)
        .build()?)
}

/// Applies pending migrations on a dedicated connection (no statement timeout, so long index
/// builds are fine). Needs the multi-threaded tokio runtime (the harness uses `block_in_place`).
pub async fn migrate(database_url: &str) -> Result<(), BoxError> {
    let conn = AsyncPgConnection::establish(database_url).await?;
    let mut harness = AsyncMigrationHarness::new(conn);
    let applied = harness.run_pending_migrations(MIGRATIONS)?;
    for version in applied {
        tracing::info!(%version, "applied migration");
    }
    Ok(())
}

/// Logs statements slower than the threshold. Diesel's query `Display` appends the bind values
/// after `-- binds:`; that part is cut off because binds can hold token hashes and emails.
struct SlowQueryLog {
    threshold: Duration,
    started: Option<Instant>,
}

impl SlowQueryLog {
    fn new(threshold: Duration) -> Self {
        Self {
            threshold,
            started: None,
        }
    }
}

impl Instrumentation for SlowQueryLog {
    fn on_connection_event(&mut self, event: InstrumentationEvent<'_>) {
        match event {
            InstrumentationEvent::StartQuery { .. } => self.started = Some(Instant::now()),
            InstrumentationEvent::FinishQuery { query, error, .. } => {
                let Some(started) = self.started.take() else {
                    return;
                };
                let elapsed = started.elapsed();
                if elapsed >= self.threshold {
                    let text = query.to_string();
                    let sql = text.split("-- binds:").next().unwrap_or("").trim();
                    tracing::warn!(
                        ms = elapsed.as_millis() as u64,
                        failed = error.is_some(),
                        sql,
                        "slow query"
                    );
                }
            }
            _ => {}
        }
    }
}
