use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::config::Config;

/// Outgoing email. Sends happen on a background task so requests never wait on SMTP.
#[derive(Clone)]
pub struct Mailer {
    from: Mailbox,
    transport: Option<AsyncSmtpTransport<Tokio1Executor>>,
}

impl Mailer {
    pub fn new(config: &Config) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let from: Mailbox = config.mail_from.parse()?;
        let transport = match &config.smtp {
            None => None,
            Some(smtp) => {
                let mut builder = if smtp.tls {
                    AsyncSmtpTransport::<Tokio1Executor>::relay(&smtp.host)?
                } else {
                    AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&smtp.host)
                }
                .port(smtp.port);
                if !smtp.user.is_empty() {
                    builder = builder
                        .credentials(Credentials::new(smtp.user.clone(), smtp.pass.clone()));
                }
                Some(builder.build())
            }
        };
        if transport.is_none() {
            tracing::warn!("SMTP_HOST is empty: emails will be written to the log instead of sent");
        }
        Ok(Self { from, transport })
    }

    pub fn send(&self, to: &str, subject: &str, body: String) {
        let Some(transport) = self.transport.clone() else {
            tracing::info!(%to, %subject, %body, "email (not sent, no SMTP configured)");
            return;
        };
        let to_box: Mailbox = match to.parse() {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!(%to, %err, "invalid recipient address");
                return;
            }
        };
        let message = Message::builder()
            .from(self.from.clone())
            .to(to_box)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(body);
        let message = match message {
            Ok(m) => m,
            Err(err) => {
                tracing::error!(%err, "could not build email");
                return;
            }
        };
        let to = to.to_owned();
        tokio::spawn(async move {
            if let Err(err) = transport.send(message).await {
                tracing::error!(%to, %err, "sending email failed");
            }
        });
    }
}
