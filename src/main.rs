mod config;
mod groww;
mod investorgain;
mod message;
mod model;
mod notify;
mod state;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Asia::Kolkata;
use chrono_tz::Tz;
use clap::{Parser, Subcommand};
use tokio::task::JoinSet;
use tracing::{error, info, warn};

use crate::config::Config;
use crate::investorgain::IgIpo;
use crate::model::Ipo;
use crate::notify::{Notification, Notifier};
use crate::state::State;

/// Key used in the state file for the optional "no IPOs today" notification.
const EMPTY_DAY_KEY: &str = "__no_ipos_today__";

#[derive(Parser, Debug)]
#[command(
    name = "forgottoapplyipo",
    version,
    about = "Notifies you on your phone about Indian IPOs closing today, with their grey market premium (GMP)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Check for IPOs closing today and send notifications (default)
    Check {
        /// Day to check, in IST (YYYY-MM-DD). Defaults to today.
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Print notifications instead of sending them; does not touch state
        #[arg(long)]
        dry_run: bool,
        /// Send notifications even if they were already sent today
        #[arg(long)]
        force: bool,
    },
    /// Stay running and check every day at NOTIFY_TIME (IST)
    Daemon,
    /// Send a test notification to verify your phone is set up
    TestNotify,
}

#[tokio::main]
async fn main() {
    config::load_dotenv_files();
    init_tracing();

    let cli = Cli::parse();
    if let Err(err) = run(cli).await {
        error!("{err:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let cfg = Config::from_env()?;
    match cli.command.unwrap_or(Command::Check {
        date: None,
        dry_run: false,
        force: false,
    }) {
        Command::Check { date, dry_run, force } => run_check(&cfg, date, dry_run, force).await,
        Command::Daemon => run_daemon(cfg).await,
        Command::TestNotify => {
            let client = build_client()?;
            let notifier = Notifier::from_channel(Config::channel_from_env()?);
            notifier.send(&client, &message::format_test()).await?;
            println!("Test notification sent via {}.", notifier.describe());
            Ok(())
        }
    }
}

async fn run_check(cfg: &Config, date: Option<NaiveDate>, dry_run: bool, force: bool) -> Result<()> {
    let day = date.unwrap_or_else(today_ist);
    let client = build_client()?;

    let mut ipos = collect_ipos(&client, day).await?;
    if !cfg.include_sme {
        ipos.retain(|ipo| !ipo.is_sme);
    }
    if let Some(min) = cfg.min_gmp_percent {
        ipos.retain(|ipo| {
            if ipo.meets_min_gmp_percent(Some(min)) {
                if ipo.gmp_percent().is_none() {
                    warn!(
                        "Keeping {} although its GMP is unknown (cannot check the {min:.0}% filter)",
                        ipo.name
                    );
                }
                true
            } else {
                info!(
                    "Filtered out {} (GMP {:.1}% is below the {min:.0}% minimum)",
                    ipo.name,
                    ipo.gmp_percent().unwrap_or_default()
                );
                false
            }
        });
    }
    match cfg.min_gmp_percent {
        Some(min) => info!(
            "{} IPO(s) closing on {} with GMP ≥{min:.0}%: {}",
            ipos.len(),
            day,
            if ipos.is_empty() {
                "-".to_string()
            } else {
                ipos.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", ")
            }
        ),
        None => info!(
            "{} IPO(s) closing on {}: {}",
            ipos.len(),
            day,
            if ipos.is_empty() {
                "-".to_string()
            } else {
                ipos.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", ")
            }
        ),
    }

    let snapshot = State::load(&cfg.state_file);
    let mut state = if dry_run { State::default() } else { State::load(&cfg.state_file) };

    let pending: Vec<&Ipo> = ipos
        .iter()
        .filter(|ipo| {
            if !force && snapshot.was_notified(day, &ipo.key()) {
                info!("Skipping {} (already notified today)", ipo.name);
                false
            } else {
                true
            }
        })
        .collect();

    if ipos.is_empty() {
        if !cfg.notify_when_empty {
            info!("No IPOs to notify for {day}; nothing to send");
            return Ok(());
        }
        if !force && snapshot.was_notified(day, EMPTY_DAY_KEY) {
            info!("'No IPOs today' notification already sent for {day}");
            return Ok(());
        }
        let notification = message::format_empty_day(day, cfg.min_gmp_percent);
        if dry_run {
            print_dry_run(&notification);
            return Ok(());
        }
        let notifier = Notifier::from_channel(Config::channel_from_env()?);
        notifier.send(&client, &notification).await?;
        state.mark(day, EMPTY_DAY_KEY);
        state.prune(day - ChronoDuration::days(30));
        state.save(&cfg.state_file)?;
        info!("Sent 'no IPOs today' notification via {}", notifier.describe());
        return Ok(());
    }

    if pending.is_empty() {
        info!("All IPOs closing on {day} were already notified; nothing to do");
        return Ok(());
    }

    if dry_run {
        for ipo in &pending {
            print_dry_run(&message::format_ipo(ipo));
        }
        return Ok(());
    }

    let notifier = Notifier::from_channel(Config::channel_from_env()?);
    let total = pending.len();
    let mut failures = 0usize;
    for ipo in &pending {
        let notification = message::format_ipo(ipo);
        match notifier.send(&client, &notification).await {
            Ok(()) => {
                state.mark(day, &ipo.key());
                info!(
                    "Notified: {} (GMP: {})",
                    ipo.name,
                    ipo.gmp
                        .map(|g| format!("₹{}", message::money(g)))
                        .unwrap_or_else(|| "n/a".to_string())
                );
            }
            Err(err) => {
                failures += 1;
                error!("Failed to notify for {}: {err:#}", ipo.name);
            }
        }
    }

    state.prune(day - ChronoDuration::days(30));
    state
        .save(&cfg.state_file)
        .with_context(|| format!("saving notification state to {}", cfg.state_file.display()))?;

    if failures > 0 {
        bail!("{failures} of {total} notification(s) failed via {}", notifier.describe());
    }
    Ok(())
}

/// Fetch both IPO sources, cross-reference them, and return the deduplicated
/// list of IPOs closing on `day` enriched with today's GMP.
async fn collect_ipos(client: &reqwest::Client, day: NaiveDate) -> Result<Vec<Ipo>> {
    let (groww_res, ig_res) = tokio::join!(
        groww::fetch_closing(client, day),
        investorgain::fetch_live(client, day),
    );

    let mut source_errors = 0;
    let groww_ipos = match groww_res {
        Ok(v) => v,
        Err(err) => {
            source_errors += 1;
            warn!("Groww source failed: {err:#}");
            Vec::new()
        }
    };
    let ig_rows = match ig_res {
        Ok(v) => v,
        Err(err) => {
            source_errors += 1;
            warn!("InvestorGain source failed: {err:#}");
            Vec::new()
        }
    };
    if source_errors == 2 {
        bail!("both IPO sources (Groww and InvestorGain) failed; cannot check IPOs for {day}");
    }

    let ig_today: Vec<&IgIpo> = ig_rows.iter().filter(|row| row.close == Some(day)).collect();

    // GMP pages to fetch: every InvestorGain IPO closing today, plus the
    // InvestorGain match for any Groww-only IPO (so it still gets a GMP).
    let mut gmp_paths: BTreeSet<String> = BTreeSet::new();
    for row in &ig_today {
        if let Some(path) = &row.detail_path {
            gmp_paths.insert(path.clone());
        }
    }
    let mut groww_ig_fallback: Vec<Option<String>> = Vec::with_capacity(groww_ipos.len());
    for g in &groww_ipos {
        let already_covered = ig_today.iter().any(|row| model::same_ipo(&row.name, &g.name));
        let fallback = if already_covered {
            None
        } else {
            ig_rows
                .iter()
                .find(|row| model::same_ipo(&row.name, &g.name))
                .and_then(|row| row.detail_path.clone())
        };
        if let Some(path) = &fallback {
            gmp_paths.insert(path.clone());
        }
        groww_ig_fallback.push(fallback);
    }

    let gmp_map = fetch_gmps(client, &gmp_paths).await;

    // Start with InvestorGain's closing-today rows (they carry the GMP links).
    let mut ipos: Vec<Ipo> = Vec::new();
    for row in &ig_today {
        let gmp = row
            .detail_path
            .as_ref()
            .and_then(|path| gmp_map.get(path).copied().flatten());
        let url = row.detail_url();
        ipos.push(Ipo {
            name: row.name.clone(),
            is_sme: row.is_sme,
            closes_on: Some(day),
            gmp,
            price_min: None,
            price_max: row.price,
            lot_size: None,
            subscription: None,
            url: url.clone(),
            investorgain_url: url,
        });
    }

    // Merge Groww in: it enriches price band, lot size, subscription and gives
    // a nicer apply link, and catches IPOs InvestorGain's report may not list.
    for (g, fallback_path) in groww_ipos.iter().zip(groww_ig_fallback.iter()) {
        if let Some(existing) = ipos.iter_mut().find(|e| model::same_ipo(&e.name, &g.name)) {
            existing.price_min = g.price_min.or(existing.price_min);
            existing.price_max = g.price_max.or(existing.price_max);
            existing.lot_size = g.lot_size.or(existing.lot_size);
            existing.subscription = g.subscription.or(existing.subscription);
            if g.url.is_some() {
                existing.url = g.url.clone();
            }
        } else {
            let mut ipo = g.clone();
            if ipo.gmp.is_none() {
                ipo.gmp = fallback_path
                    .as_ref()
                    .and_then(|path| gmp_map.get(path).copied().flatten());
            }
            if let Some(path) = fallback_path {
                ipo.investorgain_url = ig_rows
                    .iter()
                    .find(|row| row.detail_path.as_deref() == Some(path.as_str()))
                    .and_then(|row| row.detail_url());
            }
            ipos.push(ipo);
        }
    }

    ipos.sort_by_key(|ipo| ipo.name.to_lowercase());
    Ok(ipos)
}

/// Fetch today's GMP for each detail page, concurrently, with one retry.
async fn fetch_gmps(client: &reqwest::Client, paths: &BTreeSet<String>) -> BTreeMap<String, Option<f64>> {
    let mut set: JoinSet<(String, Option<f64>, Option<String>)> = JoinSet::new();
    for path in paths {
        let client = client.clone();
        let path = path.clone();
        set.spawn(async move {
            let mut last_err = None;
            for attempt in 1..=2 {
                match investorgain::fetch_gmp_today(&client, &path).await {
                    Ok(value) => return (path, value, None),
                    Err(err) => {
                        last_err = Some(format!("{err:#}"));
                        if attempt < 2 {
                            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        }
                    }
                }
            }
            (path, None, last_err)
        });
    }

    let mut map = BTreeMap::new();
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((path, gmp, err)) => {
                if let Some(err) = err {
                    warn!("Could not fetch GMP for {path}: {err}");
                }
                map.insert(path, gmp);
            }
            Err(err) => warn!("GMP fetch task failed: {err}"),
        }
    }
    map
}

async fn run_daemon(cfg: Config) -> Result<()> {
    info!(
        "Daemon started: checking every day at {} IST (Ctrl-C to stop)",
        cfg.notify_time.format("%H:%M")
    );
    loop {
        let now = Utc::now().with_timezone(&Kolkata);
        let next = next_run(now, cfg.notify_time);
        let wait = (next - now).to_std().unwrap_or_default();
        info!("Next check at {}", next.format("%Y-%m-%d %H:%M %Z"));
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = tokio::signal::ctrl_c() => {
                info!("Shutting down");
                return Ok(());
            }
        }
        // The first check runs as soon as the timer fires, even if the machine
        // woke up from sleep a little late.
        if let Err(err) = run_check(&cfg, None, false, false).await {
            error!("Daily check failed: {err:#}");
        }
    }
}

fn next_run(now: DateTime<Tz>, at: NaiveTime) -> DateTime<Tz> {
    let today = now.date_naive().and_time(at);
    if let Some(candidate) = Kolkata.from_local_datetime(&today).earliest() {
        if candidate > now {
            return candidate;
        }
    }
    let tomorrow = now
        .date_naive()
        .succ_opt()
        .expect("date overflow")
        .and_time(at);
    Kolkata.from_local_datetime(&tomorrow).earliest().unwrap_or(now)
}

fn today_ist() -> NaiveDate {
    Utc::now().with_timezone(&Kolkata).date_naive()
}

fn build_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) \
             Chrome/120.0 Safari/537.36 forgottoapplyipo/0.1",
        )
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .context("building HTTP client")
}

fn print_dry_run(n: &Notification) {
    println!("--- DRY RUN ---");
    println!("{}", n.title);
    println!();
    println!("{}", n.body);
    println!();
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_writer(std::io::stderr)
        .compact()
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_run_is_today_if_time_not_passed() {
        let now = Kolkata.with_ymd_and_hms(2026, 12, 17, 7, 30, 0).unwrap();
        let at = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let next = next_run(now, at);
        assert_eq!(next, Kolkata.with_ymd_and_hms(2026, 12, 17, 8, 0, 0).unwrap());
    }

    #[test]
    fn next_run_rolls_to_tomorrow_when_due() {
        let at = NaiveTime::from_hms_opt(8, 0, 0).unwrap();

        let now = Kolkata.with_ymd_and_hms(2026, 12, 17, 8, 0, 0).unwrap();
        assert_eq!(next_run(now, at), Kolkata.with_ymd_and_hms(2026, 12, 18, 8, 0, 0).unwrap());

        let later = Kolkata.with_ymd_and_hms(2026, 12, 17, 9, 15, 0).unwrap();
        assert_eq!(next_run(later, at), Kolkata.with_ymd_and_hms(2026, 12, 18, 8, 0, 0).unwrap());
    }
}
