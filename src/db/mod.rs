pub mod models;
pub mod schema;

use diesel_async::pooled_connection::AsyncDieselConnectionManager;
use diesel_async::pooled_connection::deadpool::{Object, Pool};
use diesel_async::{AsyncMigrationHarness, AsyncPgConnection};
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

pub fn pool(database_url: &str, size: usize) -> Result<DbPool, BoxError> {
    let manager = AsyncDieselConnectionManager::<AsyncPgConnection>::new(database_url);
    Ok(Pool::builder(manager).max_size(size).build()?)
}

/// Applies pending migrations. Needs the multi-threaded tokio runtime
/// (the harness uses `block_in_place`).
pub async fn migrate(pool: &DbPool) -> Result<(), BoxError> {
    let mut harness = AsyncMigrationHarness::new(pool.get().await?);
    let applied = harness.run_pending_migrations(MIGRATIONS)?;
    for version in applied {
        tracing::info!(%version, "applied migration");
    }
    Ok(())
}
