use std::env;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use chrono::NaiveTime;

/// Where phone notifications are delivered.
#[derive(Debug, Clone)]
pub enum Channel {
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

#[derive(Debug, Clone)]
pub struct Config {
    /// Time of day (IST) at which `daemon` mode runs its daily check.
    pub notify_time: NaiveTime,
    pub include_sme: bool,
    pub notify_when_empty: bool,
    /// Minimum GMP (as a percentage of the upper price band) required for an
    /// IPO to be notified. `None` disables the filter.
    pub min_gmp_percent: Option<f64>,
    pub state_file: PathBuf,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let notify_time_raw = env_non_empty("NOTIFY_TIME").unwrap_or_else(|| "10:30".to_string());
        let notify_time = parse_time(&notify_time_raw)
            .with_context(|| format!("invalid NOTIFY_TIME {notify_time_raw:?} (expected HH:MM, 24-hour)"))?;

        let state_file = match env_non_empty("STATE_FILE") {
            Some(p) => PathBuf::from(p),
            None => data_dir().join("state.json"),
        };

        Ok(Self {
            notify_time,
            include_sme: env_bool("INCLUDE_SME", true)?,
            notify_when_empty: env_bool("NOTIFY_WHEN_EMPTY", false)?,
            min_gmp_percent: env_min_percent("MIN_GMP_PERCENT", 15.0)?,
            state_file,
        })
    }

    /// Resolve the notification channel from environment variables. Kept
    /// separate from `from_env` so that `--dry-run` works without any
    /// notification credentials configured.
    pub fn channel_from_env() -> Result<Channel> {
        let explicit = env_non_empty("NOTIFY_CHANNEL").map(|c| c.to_lowercase());
        let ntfy_topic = env_non_empty("NTFY_TOPIC");
        let tg_token = env_non_empty("TELEGRAM_BOT_TOKEN");
        let tg_chat = env_non_empty("TELEGRAM_CHAT_ID");

        let channel = match explicit.as_deref() {
            Some("ntfy") => "ntfy",
            Some("telegram") => "telegram",
            Some(other) => bail!("unknown NOTIFY_CHANNEL {other:?} (expected \"ntfy\" or \"telegram\")"),
            None => {
                if ntfy_topic.is_none() && tg_token.is_some() && tg_chat.is_some() {
                    "telegram"
                } else {
                    "ntfy"
                }
            }
        };

        match channel {
            "ntfy" => {
                let topic = ntfy_topic.ok_or_else(|| {
                    anyhow!(
                        "NTFY_TOPIC is not set. Subscribe to a topic in the ntfy app and put the same \
                         topic name in NTFY_TOPIC (see README / .env.example)."
                    )
                })?;
                if topic.chars().any(char::is_whitespace) {
                    bail!("NTFY_TOPIC must not contain whitespace");
                }
                let server = env_non_empty("NTFY_SERVER").unwrap_or_else(|| "https://ntfy.sh".to_string());
                let server = server.trim_end_matches('/').to_string();
                if !server.starts_with("http://") && !server.starts_with("https://") {
                    bail!("NTFY_SERVER must start with http:// or https://");
                }
                Ok(Channel::Ntfy {
                    server,
                    topic,
                    token: env_non_empty("NTFY_TOKEN"),
                })
            }
            "telegram" => {
                let bot_token = tg_token.ok_or_else(|| anyhow!("TELEGRAM_BOT_TOKEN is not set"))?;
                let chat_id = tg_chat.ok_or_else(|| anyhow!("TELEGRAM_CHAT_ID is not set"))?;
                Ok(Channel::Telegram { bot_token, chat_id })
            }
            _ => unreachable!(),
        }
    }
}

/// Load `.env` files. The config-directory file (`~/.config/forgottoapplyipo/.env`)
/// is loaded first so scheduled jobs (launchd/cron) find it regardless of their
/// working directory; a `.env` in the current directory is loaded as a fallback.
/// Already-set environment variables always win.
pub fn load_dotenv_files() {
    let cfg_env = config_dir().join(".env");
    if cfg_env.is_file() {
        let _ = dotenvy::from_path(&cfg_env);
    }
    let _ = dotenvy::dotenv();
}

pub fn config_dir() -> PathBuf {
    if let Some(xdg) = env_non_empty("XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("forgottoapplyipo")
    } else {
        home_dir().join(".config").join("forgottoapplyipo")
    }
}

fn data_dir() -> PathBuf {
    if let Some(xdg) = env_non_empty("XDG_DATA_HOME") {
        PathBuf::from(xdg).join("forgottoapplyipo")
    } else {
        home_dir().join(".local").join("share").join("forgottoapplyipo")
    }
}

fn home_dir() -> PathBuf {
    env_non_empty("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn env_bool(key: &str, default: bool) -> Result<bool> {
    match env_non_empty(key) {
        None => Ok(default),
        Some(raw) => match raw.to_lowercase().as_str() {
            "1" | "true" | "yes" | "y" | "on" => Ok(true),
            "0" | "false" | "no" | "n" | "off" => Ok(false),
            other => bail!("invalid boolean for {key}: {other:?} (use true or false)"),
        },
    }
}

/// Parse a minimum-GMP-percentage filter. Unset falls back to `default`;
/// `off`/`none`/`0` disables the filter entirely.
fn env_min_percent(key: &str, default: f64) -> Result<Option<f64>> {
    match env_non_empty(key) {
        None => Ok(Some(default)),
        Some(raw) => parse_min_percent(&raw).with_context(|| format!("invalid {key} {raw:?}")),
    }
}

fn parse_min_percent(raw: &str) -> Result<Option<f64>> {
    let trimmed = raw.trim();
    match trimmed.to_lowercase().as_str() {
        "off" | "none" | "any" | "disabled" => return Ok(None),
        _ => {}
    }
    let value: f64 = trimmed
        .trim_end_matches('%')
        .parse()
        .map_err(|_| anyhow!("expected a percentage such as 15"))?;
    if !value.is_finite() || value < 0.0 {
        bail!("expected a non-negative percentage such as 15");
    }
    Ok(if value == 0.0 { None } else { Some(value) })
}

pub fn parse_time(raw: &str) -> Result<NaiveTime> {
    let raw = raw.trim();
    NaiveTime::parse_from_str(raw, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(raw, "%H:%M:%S"))
        .map_err(|e| anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_times() {
        assert_eq!(parse_time("10:30").unwrap(), NaiveTime::from_hms_opt(10, 30, 0).unwrap());
        assert_eq!(parse_time("18:45").unwrap(), NaiveTime::from_hms_opt(18, 45, 0).unwrap());
        assert_eq!(parse_time("7:05").unwrap(), NaiveTime::from_hms_opt(7, 5, 0).unwrap());
        assert!(parse_time("25:00").is_err());
        assert!(parse_time("").is_err());
    }

    #[test]
    fn parses_min_gmp_percent() {
        assert_eq!(parse_min_percent("15").unwrap(), Some(15.0));
        assert_eq!(parse_min_percent("12.5%").unwrap(), Some(12.5));
        assert_eq!(parse_min_percent("0").unwrap(), None);
        assert_eq!(parse_min_percent("off").unwrap(), None);
        assert!(parse_min_percent("-5").is_err());
        assert!(parse_min_percent("high").is_err());
        assert!(parse_min_percent("NaN").is_err());
    }
}
