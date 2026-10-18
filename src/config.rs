use std::env;
use std::net::SocketAddr;

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub pool_size: usize,
    pub bind_addr: SocketAddr,
    /// Frontend origin: allowed by CORS and used to build links in emails.
    pub public_origin: String,
    /// Adds `Secure` to the session cookie. Enable whenever the site is served over HTTPS.
    pub cookie_secure: bool,
    /// `None` = no SMTP configured; outgoing mail is written to the log instead.
    pub smtp: Option<SmtpConfig>,
    pub mail_from: String,
    /// Length of one story round. 24 hours in production; shorten it for local demos.
    pub round_secs: i64,
    /// Per-client rate limits. Off only in tests.
    pub rate_limit: bool,
    /// Identify clients by `X-Forwarded-For` (set by the frontend proxy). See src/ratelimit.rs.
    pub trust_proxy: bool,
    pub statement_timeout_ms: u64,
    pub slow_query_ms: u64,
    /// Run the background worker (canonization, hot ranking, cleanup) in this process.
    pub run_worker: bool,
    /// `None` = no Stripe keys configured; PlotPoints can't be bought.
    pub stripe: Option<StripeConfig>,
}

#[derive(Clone, Debug)]
pub struct StripeConfig {
    pub secret_key: String,
    /// Signs webhook deliveries (`whsec_...`).
    pub webhook_secret: String,
    /// `https://api.stripe.com` outside tests.
    pub api_base: String,
    pub currency: String,
    pub packs: Vec<Pack>,
}

/// A PlotPoints bundle for sale. Parsed from `PP_PACKS=id:points:price,...` where `price`
/// is in the currency's minor unit (cents).
#[derive(Clone, Debug, serde::Serialize)]
pub struct Pack {
    pub id: String,
    pub points: i32,
    pub price: i32,
}

impl StripeConfig {
    pub fn pack(&self, id: &str) -> Option<&Pack> {
        self.packs.iter().find(|p| p.id == id)
    }
}

pub fn parse_packs(raw: &str) -> Result<Vec<Pack>, ConfigError> {
    raw.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let bad = || ConfigError(format!("PP_PACKS entry {p:?} is not id:points:price"));
            let mut parts = p.trim().split(':');
            let (Some(id), Some(points), Some(price), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(bad());
            };
            let pack = Pack {
                id: id.to_owned(),
                points: points.parse().map_err(|_| bad())?,
                price: price.parse().map_err(|_| bad())?,
            };
            if pack.id.is_empty() || pack.points <= 0 || pack.price <= 0 {
                return Err(bad());
            }
            Ok(pack)
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub tls: bool,
}

#[derive(Debug, thiserror::Error)]
#[error("config: {0}")]
pub struct ConfigError(String);

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        let smtp_host = var_or("SMTP_HOST", "");
        let smtp = if smtp_host.is_empty() {
            None
        } else {
            Some(SmtpConfig {
                host: smtp_host,
                port: parse("SMTP_PORT", "587")?,
                user: var_or("SMTP_USER", ""),
                pass: var_or("SMTP_PASS", ""),
                tls: parse("SMTP_TLS", "true")?,
            })
        };

        let stripe_key = var_or("STRIPE_SECRET_KEY", "");
        let stripe = if stripe_key.is_empty() {
            None
        } else {
            Some(StripeConfig {
                secret_key: stripe_key,
                webhook_secret: env::var("STRIPE_WEBHOOK_SECRET").map_err(|_| {
                    ConfigError("STRIPE_WEBHOOK_SECRET is required with STRIPE_SECRET_KEY".into())
                })?,
                api_base: var_or("STRIPE_API_BASE", "https://api.stripe.com"),
                currency: var_or("STRIPE_CURRENCY", "usd"),
                packs: parse_packs(&var_or(
                    "PP_PACKS",
                    "handful:500:499,stack:1200:999,hoard:2600:1999",
                ))?,
            })
        };

        Ok(Self {
            database_url: env::var("DATABASE_URL")
                .map_err(|_| ConfigError("DATABASE_URL is not set".into()))?,
            pool_size: parse("DATABASE_POOL_SIZE", "16")?,
            bind_addr: parse("BIND_ADDR", "127.0.0.1:5431")?,
            public_origin: var_or("PUBLIC_ORIGIN", "http://localhost:5173"),
            cookie_secure: parse("COOKIE_SECURE", "true")?,
            smtp,
            mail_from: var_or("MAIL_FROM", "StoryTime <no-reply@storytime.local>"),
            round_secs: parse::<i64>("ROUND_MINUTES", "1440")? * 60,
            run_worker: parse("RUN_WORKER", "true")?,
            rate_limit: parse("RATE_LIMIT", "true")?,
            trust_proxy: parse("TRUST_PROXY", "false")?,
            statement_timeout_ms: parse("STATEMENT_TIMEOUT_MS", "5000")?,
            slow_query_ms: parse("SLOW_QUERY_MS", "100")?,
            stripe,
        })
    }
}

impl Config {
    pub fn pool_settings(&self) -> crate::db::PoolSettings {
        let mut s = crate::db::PoolSettings::new(self.pool_size);
        s.statement_timeout = std::time::Duration::from_millis(self.statement_timeout_ms);
        s.slow_query = std::time::Duration::from_millis(self.slow_query_ms);
        s
    }
}

fn var_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_owned())
}

fn parse<T: std::str::FromStr>(key: &str, default: &str) -> Result<T, ConfigError> {
    let raw = var_or(key, default);
    raw.parse()
        .map_err(|_| ConfigError(format!("{key}={raw:?} is not valid")))
}
