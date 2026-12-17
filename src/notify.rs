use anyhow::{bail, Context, Result};
use serde_json::json;

use crate::config::Channel;

#[derive(Debug, Clone)]
pub struct Notification {
    pub title: String,
    pub body: String,
    /// URL opened when the notification is tapped (used by ntfy).
    pub click: Option<String>,
    /// ntfy emoji tags.
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Notifier {
    Ntfy {
        server: String,
        topic: String,
        token: Option<String>,
    },
    Telegram {
        bot_token: String,
        chat_id: String,
    },
}

impl Notifier {
    pub fn from_channel(channel: Channel) -> Self {
        match channel {
            Channel::Ntfy { server, topic, token } => Notifier::Ntfy { server, topic, token },
            Channel::Telegram { bot_token, chat_id } => Notifier::Telegram { bot_token, chat_id },
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Notifier::Ntfy { server, topic, .. } => format!("ntfy ({server}, topic {topic})"),
            Notifier::Telegram { chat_id, .. } => format!("Telegram (chat {chat_id})"),
        }
    }

    pub async fn send(&self, client: &reqwest::Client, n: &Notification) -> Result<()> {
        match self {
            Notifier::Ntfy { server, topic, token } => send_ntfy(client, server, topic, token.as_deref(), n).await,
            Notifier::Telegram { bot_token, chat_id } => send_telegram(client, bot_token, chat_id, n).await,
        }
    }
}

/// Publish via ntfy's JSON API: POST https://ntfy.sh/ with {topic, title, message, ...}.
async fn send_ntfy(
    client: &reqwest::Client,
    server: &str,
    topic: &str,
    token: Option<&str>,
    n: &Notification,
) -> Result<()> {
    let mut payload = json!({
        "topic": topic,
        "title": n.title,
        "message": n.body,
        "priority": 4,
        "tags": n.tags,
    });
    if let Some(click) = &n.click {
        payload["click"] = json!(click);
    }

    let mut req = client.post(format!("{server}/")).json(&payload);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }

    let resp = req.send().await.context("sending ntfy notification")?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        bail!("ntfy returned HTTP {status}: {}", truncate(text.trim(), 200));
    }
    Ok(())
}

async fn send_telegram(client: &reqwest::Client, bot_token: &str, chat_id: &str, n: &Notification) -> Result<()> {
    let text = format!("{}\n\n{}", n.title, n.body);
    let payload = json!({
        "chat_id": chat_id,
        "text": text,
        "disable_web_page_preview": true,
    });
    let resp = client
        .post(format!("https://api.telegram.org/bot{bot_token}/sendMessage"))
        .json(&payload)
        .send()
        .await
        .context("sending Telegram notification")?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("Telegram returned HTTP {status}: {}", truncate(body.trim(), 200));
    }
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    if parsed.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        bail!("Telegram rejected the message: {}", truncate(body.trim(), 200));
    }
    Ok(())
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}
