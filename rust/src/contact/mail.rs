use std::time::Duration;

use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{
        Mailbox,
        header::{ContentTransferEncoding, ContentType},
    },
    transport::smtp::authentication::{Credentials, Mechanism},
};

use super::{Failure, Fields};
use crate::{
    config::{Config, PublicUrl},
    jsenv::js_trim,
    templates::PublishedPhoto,
};

const TIMEOUT: Duration = Duration::from_secs(20);

pub(super) struct Mailer {
    site: String,
    public_url: PublicUrl,
    from: Address,
    to: Address,
    transport: AsyncSmtpTransport<Tokio1Executor>,
}

impl Mailer {
    pub(super) fn addresses(cfg: &Config) -> Result<(Address, Address), Failure> {
        let mail = &cfg.mail;
        if mail.user.is_empty()
            || mail.password.is_empty()
            || cfg.contact_to.is_empty()
            || mail
                .user
                .to_ascii_lowercase()
                .contains("yourname@gmail.com")
        {
            return Err(Failure::Unavailable);
        }
        Ok((
            mail.user.parse().map_err(|_| Failure::Delivery)?,
            cfg.contact_to.parse().map_err(|_| Failure::Delivery)?,
        ))
    }

    pub(super) fn new(cfg: &Config) -> Result<Self, Failure> {
        let (from, to) = Self::addresses(cfg)?;
        let mail = &cfg.mail;
        let builder = if mail.secure {
            AsyncSmtpTransport::<Tokio1Executor>::relay(&mail.host)
                .map_err(|_| Failure::Delivery)?
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&mail.host)
        };
        let transport = builder
            .port(mail.port)
            .authentication(vec![Mechanism::Plain])
            .credentials(Credentials::new(mail.user.clone(), mail.password.clone()))
            .timeout(Some(TIMEOUT))
            .build();
        Ok(Self {
            site: cfg.site_name.clone(),
            public_url: cfg.public_url.clone(),
            from,
            to,
            transport,
        })
    }

    fn photo_reference(&self, photo: &PublishedPhoto) -> String {
        let link = self.public_url.path(&photo.link);
        format!("Photo enquiry: {link}\nFile: {}\n\n", photo.file)
    }

    fn message(
        &self,
        fields: &Fields,
        reply: Address,
        photos: &[PublishedPhoto],
    ) -> Result<Message, Failure> {
        let Fields {
            name,
            email,
            message,
            ..
        } = fields;
        let site = &self.site;
        let (subject, boundary) = if photos.is_empty() {
            ("New message", "")
        } else {
            ("Photo enquiry", "--- Visitor message ---\n")
        };
        let reference: String = photos
            .iter()
            .map(|photo| self.photo_reference(photo))
            .collect();
        Message::builder()
            .from(Mailbox::new(Some(one_line(&format!("{site} · Portfolio"))), self.from.clone()))
            .to(Mailbox::new(None, self.to.clone()))
            .reply_to(Mailbox::new(Some(one_line(name)), reply))
            .subject(one_line(&format!("{subject} from {name} via your portfolio")))
            .message_id(None)
            .header(ContentType::TEXT_PLAIN)
            .header(ContentTransferEncoding::Base64)
            .body(format!("{reference}{boundary}{message}\n\n— {name}\n{email}\n\nSent from the contact form on {site}'s portfolio. Reply to this email to answer {name} directly."))
            .map_err(|_| Failure::Delivery)
    }

    pub(super) async fn send(
        &self,
        fields: &Fields,
        reply: Address,
        photos: &[PublishedPhoto],
    ) -> Result<(), Failure> {
        // Bound the entire exchange, including name resolution. SMTP diagnostics
        // may quote addresses, commands or credentials, so never forward them.
        let message = self.message(fields, reply, photos)?;
        tokio::time::timeout(TIMEOUT, self.transport.send(message))
            .await
            .map_err(|_| Failure::Delivery)?
            .map_err(|_| Failure::Delivery)?;
        Ok(())
    }
}

// Match mailer.js's single space for a run of CR/LF, only in headers.
fn one_line(text: &str) -> String {
    let mut result = String::new();
    let mut last_break = false;
    for ch in text.chars() {
        let line_break = matches!(ch, '\r' | '\n');
        if !line_break || !last_break {
            result.push(if line_break { ' ' } else { ch });
        }
        last_break = line_break;
    }
    js_trim(&result).to_owned()
}
