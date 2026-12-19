# forgottoapplyipo

A small Rust agent that checks every day for **Indian IPOs that close today** and sends a
notification to your phone with the **IPO name, grey market premium (GMP)**, price band,
lot size and subscription status — so you don't forget to apply on the last day.

```
Closing today: Sagar Defence Engineering (Mainboard)

GMP: ₹26.5 (+27.0%)
Price band: ₹98
Lot: 153 shares (min investment ≈ ₹14,994)
Subscribed: 0.47x so far
Last day to apply: 17 Dec 2026 (cutoff 5:00 PM IST)

https://groww.in/ipo/sagar-defence-engineering-ipo
```

## Screenshots

_Illustrative mockups — real GMP values change through the day._

| On your phone (ntfy) | `check --dry-run` in the terminal |
| --- | --- |
| <img src="docs/screenshots/phone-ntfy.png" alt="ntfy notification on a phone lock screen: Closing today: Sagar Defence Engineering (Mainboard), with GMP, price band, lot size, subscription and link" width="300"> | <img src="docs/screenshots/cli-dry-run.png" alt="Terminal running forgottoapplyipo check --dry-run, showing the GMP filter log line and a formatted notification preview" width="620"> |

GitHub Actions runs the same check every morning at 10:37 AM IST and pushes the result to
your phone even when your laptop is asleep — see [Schedule it daily](#4-schedule-it-daily).

## How it works

| What | Source |
| --- | --- |
| IPOs open now / closing today | [Groww IPO page](https://groww.in/ipo) — its embedded `__NEXT_DATA__` JSON (`openDataList` + `closedDataList`) gives closing timestamps, price band, lot size and subscription |
| Closing-today cross-check + GMP | [InvestorGain live IPO report](https://www.investorgain.com/report/ipo-gmp-live/331/) for the list of IPOs and detail links, then each IPO's `/gmp/...` page for today's GMP |
| Phone notification | [ntfy](https://ntfy.sh) by default (no account needed), or Telegram |

The two IPO sources are merged and de-duplicated by company name, so the agent still works
if one of them changes its page format or is temporarily down (it logs a warning and uses the
other). GMP is fetched concurrently only for the handful of IPOs closing that day.

Each IPO produces one notification. A state file records what was already sent for the day,
so running the check more than once does not spam you.

By default only IPOs with a **GMP of at least 15%** (of the upper price band) are notified,
so low-premium listings don't drown out the interesting ones. Set `MIN_GMP_PERCENT` to change
the threshold, or to `0`/`off` to get every IPO closing today. If an IPO's GMP can't be read,
it is still notified (with `GMP: not available right now`) rather than silently dropped.

## Quick start

### 1. Build

Requires Rust (install from <https://rustup.rs> if you don't have it):

```sh
cargo build --release
# optional: put the binary on your PATH
install -m 755 target/release/forgottoapplyipo ~/.local/bin/forgottoapplyipo
```

### 2. Set up phone notifications (ntfy — 2 minutes)

1. Install the **ntfy** app on your phone ([iOS](https://apps.apple.com/app/ntfy/id1625396347),
   [Android](https://play.google.com/store/apps/details?id=io.heckel.ntfy)).
2. In the app, tap **+** and subscribe to a topic. Pick a long random name, e.g.
   `ipo-7f3a9c2e1b4d9a10` (`openssl rand -hex 8`). Anyone who knows the topic name on
   ntfy.sh can read it, so treat it like a password.
3. Configure the agent:

```sh
mkdir -p ~/.config/forgottoapplyipo
cp .env.example ~/.config/forgottoapplyipo/.env
# edit ~/.config/forgottoapplyipo/.env and set NTFY_TOPIC to your topic
```

Settings are read from `~/.config/forgottoapplyipo/.env` first, then a `.env` in the current
directory. Real environment variables always win.

> **Prefer Telegram?** Put `NOTIFY_CHANNEL=telegram`, `TELEGRAM_BOT_TOKEN` and
> `TELEGRAM_CHAT_ID` in the `.env` instead. Create a bot with @BotFather, send it a message,
> then read your chat id from `https://api.telegram.org/bot<TOKEN>/getUpdates`.

### 3. Test

```sh
# should pop up on your phone
forgottoapplyipo test-notify

# see what would be sent today, without sending or touching state
# (works without any notification config)
forgottoapplyipo check --dry-run

# check some other day
forgottoapplyipo check --dry-run --date 2026-12-18
```

### 4. Schedule it daily

**Option A — launchd (recommended on macOS).** Runs at 10:30 local time (10:30 AM IST on an
Indian Mac) and, if the Mac was asleep, once it wakes:

```sh
deploy/install-launchd.sh ~/.local/bin/forgottoapplyipo
tail -f ~/Library/Logs/forgottoapplyipo.log
```

**Option B — daemon mode.** Keeps running and checks daily at `NOTIFY_TIME` (default 10:30 IST):

```sh
forgottoapplyipo daemon
```

**Option C — cron.** For example, 10:30 AM IST every day:

```cron
30 10 * * * /Users/you/.local/bin/forgottoapplyipo check >> /tmp/forgottoapplyipo.log 2>&1
```

**Option D — GitHub Actions (runs in the cloud, even when your laptop is asleep).** The
included workflow [`.github/workflows/daily.yml`](.github/workflows/daily.yml) builds the
agent and runs `check` every day. It can also be started manually from the repo's
**Actions** tab (tick *dry run* there to only print notifications to the log). Add your
topic as an encrypted repository secret — never commit it:

```sh
gh secret set NTFY_TOPIC --repo <you>/forgottoapplyipo
# optional repo variables: NTFY_SERVER, INCLUDE_SME, MIN_GMP_PERCENT, NOTIFY_WHEN_EMPTY
# optional secret: NTFY_TOKEN
```

GitHub's scheduler is **best-effort**: runs can start late, or be dropped entirely under
load (especially at minute 0 of the hour), and newly added schedules can take a while to
register. To make that harmless, the workflow has three scheduled attempts per day at
off-peak minutes — **10:37 IST, 14:07 IST and 15:37 IST** (05:07, 08:37 and 10:07 UTC) — and
persists the notified-state file in the Actions cache. The first attempt that runs sends
today's notifications and saves the state; later attempts restore it and skip anything
already sent. A manual re-run on the same day therefore doesn't spam you either (delete the
`ipo-state-*` caches under Actions → Caches if you ever want to reset it).

Other notes: GitHub disables scheduled workflows in public repos after 60 days without
repository activity (any push re-enables it, or click **Enable workflow** in the Actions
tab); the cloud and local state files are separate, so run either the workflow or the
launchd job as your primary scheduler, not both.

## Commands

| Command | Description |
| --- | --- |
| `forgottoapplyipo` / `forgottoapplyipo check` | Check IPOs closing today (IST), notify, exit |
| `forgottoapplyipo check --dry-run` | Print notifications to stdout instead of sending |
| `forgottoapplyipo check --date YYYY-MM-DD` | Check a specific date (useful for testing) |
| `forgottoapplyipo check --force` | Send again even if already notified today |
| `forgottoapplyipo daemon` | Run forever, checking daily at `NOTIFY_TIME` (IST) |
| `forgottoapplyipo test-notify` | Send a test notification |

## Configuration

All settings are environment variables (or lines in `.env`):

| Variable | Default | Description |
| --- | --- | --- |
| `NTFY_TOPIC` | — | ntfy topic to publish to (required for ntfy) |
| `NTFY_SERVER` | `https://ntfy.sh` | ntfy server (self-hosted works too) |
| `NTFY_TOKEN` | — | Optional bearer token for protected topics |
| `NOTIFY_CHANNEL` | `ntfy` | `ntfy` or `telegram` (auto-picks `telegram` if only Telegram creds are set) |
| `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID` | — | Telegram credentials |
| `NOTIFY_TIME` | `10:30` | Daily check time for `daemon` mode (24h, IST) |
| `INCLUDE_SME` | `true` | Set `false` to ignore SME IPOs |
| `MIN_GMP_PERCENT` | `15` | Only notify for IPOs whose GMP is at least this % of the upper price band (`0`/`off` disables the filter) |
| `NOTIFY_WHEN_EMPTY` | `false` | Send a "no IPOs closing today" notification when the list is empty |
| `STATE_FILE` | `~/.local/share/forgottoapplyipo/state.json` | Where already-notified keys are stored |
| `RUST_LOG` | `info` | Log verbosity (`debug`, `info`, `warn`, ...) |

## Notes & limitations

- **GMP is unofficial.** It comes from InvestorGain's grey market data and can change through
  the day (and differs between sources). Treat it as a sentiment indicator, not a guarantee.
- If the GMP page can't be read, the notification is still sent with `GMP: not available right now`
  (each GMP page is retried once) — the `MIN_GMP_PERCENT` filter never hides an IPO just
  because its GMP is temporarily unknown.
- Groww's IPO page moves IPOs from "open" to "closed" at the 5 PM IST cutoff; the agent looks
  at both lists, so a late run on the same day still catches them.
- This scrapes public web pages (no official APIs), so a site redesign can break a source.
  The other source keeps working and a `WARN` line appears in the log.
- Dates and schedules use IST (`Asia/Kolkata`). The launchd schedule uses your Mac's local
  timezone.
- The state file is tiny JSON (`{"notified": {"2026-12-17": ["dasra healthcare", ...]}}`) and
  entries older than 30 days are pruned automatically.
- This is a personal reminder tool, not investment advice. Verify details on NSE/BSE or your
  broker before applying.

## Development

```sh
cargo test     # unit tests for parsers, name matching, formatting, state, scheduling
cargo build --release
```

Layout: `src/groww.rs` and `src/investorgain.rs` (sources), `src/model.rs` (IPO model +
name matching), `src/message.rs` (notification text), `src/notify.rs` (ntfy/Telegram senders),
`src/state.rs` (dedupe state), `src/config.rs` (env config), `src/main.rs` (CLI, merge, daemon).
