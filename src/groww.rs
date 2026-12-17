use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Asia::Kolkata;
use serde_json::Value;

use crate::model::Ipo;

pub const IPO_PAGE: &str = "https://groww.in/ipo";

/// Fetch Groww's IPO listing page and return every IPO whose bid window closes
/// on `day` (IST).
///
/// Groww exposes its data as clean JSON in the page's `__NEXT_DATA__` script:
///   - `openDataList`: currently open IPOs, with `bidEndTimestamp`
///   - `closedDataList`: recently closed IPOs, with `closingDate`
///
/// IPOs closing today live in `openDataList` during the day and move to
/// `closedDataList` after the 5 PM IST cutoff, so we look at both.
pub async fn fetch_closing(client: &reqwest::Client, day: NaiveDate) -> Result<Vec<Ipo>> {
    let html = client
        .get(IPO_PAGE)
        .header("Accept", "text/html,application/xhtml+xml")
        .header("Cache-Control", "no-cache")
        .send()
        .await
        .context("requesting Groww IPO page")?
        .error_for_status()
        .context("Groww IPO page returned an error status")?
        .text()
        .await
        .context("reading Groww IPO page")?;
    parse_closing(&html, day)
}

pub fn parse_closing(html: &str, day: NaiveDate) -> Result<Vec<Ipo>> {
    let json = extract_next_data(html).ok_or_else(|| anyhow!("__NEXT_DATA__ not found on Groww IPO page"))?;
    let v: Value = serde_json::from_str(json).context("parsing Groww __NEXT_DATA__")?;
    let page = v
        .pointer("/props/pageProps")
        .ok_or_else(|| anyhow!("props.pageProps missing from Groww data"))?;

    let mut ipos = Vec::new();

    if let Some(list) = page.get("openDataList").and_then(Value::as_array) {
        for item in list {
            if let Some(ipo) = parse_open_item(item) {
                if ipo.closes_on == Some(day) {
                    ipos.push(ipo);
                }
            }
        }
    }

    if let Some(list) = page.get("closedDataList").and_then(Value::as_array) {
        for item in list {
            if let Some(ipo) = parse_closed_item(item) {
                if ipo.closes_on == Some(day) {
                    ipos.push(ipo);
                }
            }
        }
    }

    Ok(ipos)
}

fn parse_open_item(item: &Value) -> Option<Ipo> {
    let name = item.get("companyName")?.as_str()?.trim().to_string();
    let end_ms = item.get("bidEndTimestamp")?.as_i64()?;
    let closes = DateTime::<Utc>::from_timestamp_millis(end_ms)?
        .with_timezone(&Kolkata)
        .date_naive();

    let categories = item.get("categories").and_then(Value::as_array);
    let regular = categories
        .and_then(|cats| {
            cats.iter()
                .find(|c| c.get("category").and_then(Value::as_str) == Some("IND"))
        })
        .or_else(|| categories.and_then(|cats| cats.first()));

    let (price_min, price_max, lot_size) = match regular {
        Some(c) => (
            c.get("minPrice").and_then(Value::as_f64),
            c.get("maxPrice").and_then(Value::as_f64),
            c.get("lotSize").and_then(Value::as_u64),
        ),
        None => (None, None, None),
    };

    Some(Ipo {
        name,
        is_sme: item.get("isSme").and_then(Value::as_bool).unwrap_or(false),
        closes_on: Some(closes),
        gmp: None,
        price_min,
        price_max,
        lot_size,
        subscription: item.get("overallSubscription").and_then(Value::as_f64),
        url: item
            .get("searchId")
            .and_then(Value::as_str)
            .map(|s| format!("https://groww.in/ipo/{s}")),
        investorgain_url: None,
    })
}

fn parse_closed_item(item: &Value) -> Option<Ipo> {
    let name = item.get("companyName")?.as_str()?.trim().to_string();
    let closes = item
        .get("closingDate")?
        .as_str()
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())?;
    let issue_price = item.get("issuePrice").and_then(Value::as_f64);

    Some(Ipo {
        name,
        is_sme: item.get("isSme").and_then(Value::as_bool).unwrap_or(false),
        closes_on: Some(closes),
        gmp: None,
        price_min: None,
        price_max: issue_price,
        lot_size: None,
        subscription: item.get("overallSubscription").and_then(Value::as_f64),
        url: item
            .get("searchId")
            .and_then(Value::as_str)
            .map(|s| format!("https://groww.in/ipo/{s}")),
        investorgain_url: None,
    })
}

fn extract_next_data(html: &str) -> Option<&str> {
    let marker = html.find("__NEXT_DATA__")?;
    let after_marker = &html[marker..];
    let tag_close = after_marker.find('>')?;
    // The `>` must close the opening <script> tag, not something after it.
    if after_marker[..tag_close].contains('<') {
        return None;
    }
    let start = marker + tag_close + 1;
    let rest = &html[start..];
    let end = rest.find("</script>")?;
    Some(rest[..end].trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn sample_html() -> String {
        // 2026-12-18 17:00 IST == 2026-12-18 11:30 UTC
        let end_ms = 1_797_593_400_000i64;
        let data = serde_json::json!({
            "props": { "pageProps": {
                "openDataList": [
                    {
                        "searchId": "svatantra-microfin-ipo",
                        "companyName": "Svatantra Microfin",
                        "isSme": false,
                        "bidEndTimestamp": end_ms,
                        "overallSubscription": 0.47,
                        "categories": [
                            {"category": "EMP", "minPrice": 94, "maxPrice": 100, "lotSize": 136},
                            {"category": "IND", "minPrice": 104, "maxPrice": 110, "lotSize": 136}
                        ]
                    },
                    {
                        "searchId": "later-ipo",
                        "companyName": "Later IPO",
                        "isSme": false,
                        "bidEndTimestamp": end_ms + 3 * 86_400_000i64,
                        "categories": [{"category": "IND", "minPrice": 10, "maxPrice": 20, "lotSize": 100}]
                    }
                ],
                "closedDataList": [
                    {
                        "searchId": "dasra-healthcare-ipo",
                        "companyName": "Dasra Healthcare",
                        "isSme": true,
                        "issuePrice": 194,
                        "closingDate": "2026-12-18",
                        "overallSubscription": 2.04
                    },
                    {
                        "searchId": "old-ipo",
                        "companyName": "Old IPO",
                        "isSme": false,
                        "issuePrice": 50,
                        "closingDate": "2026-12-15"
                    }
                ]
            }}
        });
        format!(
            "<html><head><script id=\"__NEXT_DATA__\" type=\"application/json\">{data}</script></head></html>"
        )
    }

    #[test]
    fn keeps_only_ipos_closing_on_the_day() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let ipos = parse_closing(&sample_html(), day).unwrap();
        let names: Vec<&str> = ipos.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Svatantra Microfin", "Dasra Healthcare"]);

        let s = &ipos[0];
        assert!(!s.is_sme);
        assert_eq!(s.price_min, Some(104.0));
        assert_eq!(s.price_max, Some(110.0));
        assert_eq!(s.lot_size, Some(136));
        assert_eq!(s.url.as_deref(), Some("https://groww.in/ipo/svatantra-microfin-ipo"));

        let d = &ipos[1];
        assert!(d.is_sme);
        assert_eq!(d.price_max, Some(194.0));
        assert_eq!(d.closes_on, Some(day));
    }

    #[test]
    fn errors_when_data_script_missing() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        assert!(parse_closing("<html><body>nope</body></html>", day).is_err());
    }
}
