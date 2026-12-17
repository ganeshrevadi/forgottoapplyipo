use anyhow::{anyhow, Context, Result};
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde_json::Value;

pub const BASE: &str = "https://www.investorgain.com";
pub const LIVE_PAGE: &str = "https://www.investorgain.com/report/ipo-gmp-live/331/";

const FLIGHT_CHUNK_RE: &str = r#"self\.__next_f\.push\(\[1,("(?:[^"\\]|\\.)*")\]\)"#;

/// One row of InvestorGain's live IPO report.
#[derive(Debug, Clone)]
pub struct IgIpo {
    pub name: String,
    pub is_sme: bool,
    pub close: Option<NaiveDate>,
    /// Upper end of the price band, in rupees.
    pub price: Option<f64>,
    /// Path of the IPO's GMP detail page, e.g. `/gmp/sagar-defence-engineering-ipo/2387/`.
    pub detail_path: Option<String>,
}

impl IgIpo {
    pub fn detail_url(&self) -> Option<String> {
        self.detail_path
            .as_deref()
            .map(|p| format!("{BASE}{}", if p.starts_with('/') { p.to_string() } else { format!("/{p}") }))
    }
}

/// Fetch InvestorGain's live IPO report (open, upcoming and recently closed
/// IPOs, mainboard + SME). `today` is used to attach a year to the report's
/// year-less "17-Dec" style dates.
pub async fn fetch_live(client: &reqwest::Client, today: NaiveDate) -> Result<Vec<IgIpo>> {
    let html = client
        .get(LIVE_PAGE)
        .header("Accept", "text/html,application/xhtml+xml")
        .header("Cache-Control", "no-cache")
        .send()
        .await
        .context("requesting InvestorGain live IPO report")?
        .error_for_status()
        .context("InvestorGain live IPO report returned an error status")?
        .text()
        .await
        .context("reading InvestorGain live IPO report")?;
    parse_live(&html, today)
}

/// The report table is rendered client-side, but the server embeds the raw
/// table rows (including each IPO's GMP detail link) as JSON in the Next.js
/// flight payload. Pull `initialTableResponse.reportTableData` out of it.
pub fn parse_live(html: &str, today: NaiveDate) -> Result<Vec<IgIpo>> {
    let flight = collect_flight_payload(html);
    let key = flight
        .find("\"initialTableResponse\":")
        .ok_or_else(|| anyhow!("initialTableResponse not found in InvestorGain page"))?;
    let object = find_json_object(&flight, key)
        .ok_or_else(|| anyhow!("could not locate initialTableResponse JSON"))?;
    let table: Value = serde_json::from_str(object).context("parsing InvestorGain table JSON")?;
    let rows = table
        .get("reportTableData")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("reportTableData missing from InvestorGain table"))?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let name = row
            .get("~ipo_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let is_sme = row
            .get("~ipo_category1")
            .and_then(Value::as_str)
            .is_some_and(|c| c.eq_ignore_ascii_case("sme"));
        let close = row
            .get("Close")
            .and_then(Value::as_str)
            .and_then(|s| parse_day_month(s, today));
        let price = row
            .get("Price (₹)")
            .and_then(Value::as_str)
            .and_then(|s| s.trim().replace(',', "").parse::<f64>().ok())
            .filter(|p| *p > 0.0);
        let detail_path = row
            .get("~urlrewrite_folder_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string);

        out.push(IgIpo {
            name: name.to_string(),
            is_sme,
            close,
            price,
            detail_path,
        });
    }
    Ok(out)
}

/// Fetch the latest GMP for one IPO from its InvestorGain detail page.
/// The value is exposed in the page's meta description, e.g.
/// "Sagar Defence Engineering IPO Latest GMP Today is ₹26.5.".
pub async fn fetch_gmp_today(client: &reqwest::Client, path: &str) -> Result<Option<f64>> {
    let url = if path.starts_with("http") {
        path.to_string()
    } else if path.starts_with('/') {
        format!("{BASE}{path}")
    } else {
        format!("{BASE}/{path}")
    };
    let html = client
        .get(&url)
        .header("Accept", "text/html,application/xhtml+xml")
        .send()
        .await
        .with_context(|| format!("requesting GMP page {url}"))?
        .error_for_status()
        .with_context(|| format!("GMP page {url} returned an error status"))?
        .text()
        .await
        .with_context(|| format!("reading GMP page {url}"))?;
    Ok(parse_gmp_from_html(&html))
}

/// Extract today's GMP (₹ per share) from an InvestorGain detail page.
pub fn parse_gmp_from_html(html: &str) -> Option<f64> {
    let description = meta_description(html)?;
    let text = unescape_html(&description);
    let marker = "Latest GMP Today is";
    let idx = text.find(marker)?;
    let rest = &text[idx + marker.len()..];
    let start = rest.find('₹').map(|i| i + '₹'.len_utf8())?;
    let tail = rest[start..].trim_start();
    let number: String = tail
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .filter(|c| *c != ',')
        .collect();
    let number = number.trim_end_matches('.');
    if number.is_empty() {
        return None;
    }
    number.parse::<f64>().ok()
}

/// Concatenate all Next.js flight payload strings embedded in the page.
fn collect_flight_payload(html: &str) -> String {
    let re = Regex::new(FLIGHT_CHUNK_RE).expect("valid flight regex");
    let mut buf = String::new();
    for caps in re.captures_iter(html) {
        if let Some(m) = caps.get(1) {
            if let Ok(decoded) = serde_json::from_str::<String>(m.as_str()) {
                buf.push_str(&decoded);
            }
        }
    }
    buf
}

/// Given a byte offset inside `buf`, find the JSON object that starts at or
/// after it and return its slice (string-aware brace matching).
fn find_json_object(buf: &str, from: usize) -> Option<&str> {
    let bytes = buf.as_bytes();
    let mut i = from;
    while i < bytes.len() && bytes[i] != b'{' {
        i += 1;
    }
    let start = i;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else {
            match b {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&buf[start..=i]);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Parse year-less dates like "17-Dec" (or "17 Dec") from the report.
/// The year is picked so the resulting date is the closest occurrence to
/// `today`, handling December -> January rollovers.
pub fn parse_day_month(raw: &str, today: NaiveDate) -> Option<NaiveDate> {
    let cleaned = raw.trim();
    if cleaned.is_empty() {
        return None;
    }
    // Full dates are passed through unchanged.
    if let Ok(d) = NaiveDate::parse_from_str(cleaned, "%d-%b-%Y") {
        return Some(d);
    }
    if let Ok(d) = NaiveDate::parse_from_str(cleaned, "%Y-%m-%d") {
        return Some(d);
    }
    let normalized = cleaned.replace(' ', "-");
    let month_day = normalized.split('-').take(2).collect::<Vec<_>>().join("-");
    let with_year = format!("{month_day}-{}", today.year());
    let mut date = NaiveDate::parse_from_str(&with_year, "%d-%b-%Y").ok()?;
    let diff = (date - today).num_days();
    if diff > 183 {
        date = date.with_year(today.year() - 1)?;
    } else if diff < -183 {
        date = date.with_year(today.year() + 1)?;
    }
    Some(date)
}

fn meta_description(html: &str) -> Option<String> {
    let needle = "name=\"description\"";
    let mut search_from = 0;
    while let Some(rel) = html[search_from..].find(needle) {
        let pos = search_from + rel;
        let tag_start = html[..pos].rfind("<meta").unwrap_or(0);
        let tag_end = html[pos..].find('>').map(|i| pos + i)?;
        let tag = &html[tag_start..=tag_end];
        if let Some(c) = attribute_value(tag, "content") {
            return Some(c);
        }
        search_from = tag_end + 1;
    }
    None
}

fn attribute_value(tag: &str, attr: &str) -> Option<String> {
    let pattern = format!("{attr}=\"");
    let start = tag.find(&pattern)? + pattern.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn unescape_html(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&#8377;", "₹")
        .replace("&#x20B9;", "₹")
        .replace("&#x20b9;", "₹")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flight_page(json_payload: &str) -> String {
        let script = serde_json::to_string(json_payload).unwrap();
        format!(
            "<html><head><script>self.__next_f.push([1,{script}])</script></head><body></body></html>"
        )
    }

    #[test]
    fn parses_report_rows_from_flight_payload() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let items = serde_json::json!({
            "initialTableResponse": {
                "msg": 1,
                "reportTableData": [
                    {
                        "~ipo_name": "Dasra Healthcare",
                        "~ipo_category1": "SME",
                        "~ipo_status1": "C",
                        "~urlrewrite_folder_name": "/gmp/dasra-healthcare-ipo/1680/",
                        "Close": "17-Dec",
                        "Price (₹)": "194"
                    },
                    {
                        "~ipo_name": "Sagar Defence Engineering",
                        "~ipo_category1": "IPO",
                        "~ipo_status1": "U",
                        "~urlrewrite_folder_name": "/gmp/sagar-defence-engineering-ipo/2387/",
                        "Close": "24-Dec",
                        "Price (₹)": "98"
                    }
                ]
            }
        });
        let html = flight_page(&format!("34:T565,{}", items));
        let rows = parse_live(&html, today).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Dasra Healthcare");
        assert!(rows[0].is_sme);
        assert_eq!(rows[0].close, Some(today));
        assert_eq!(rows[0].price, Some(194.0));
        assert_eq!(rows[0].detail_url().unwrap(), "https://www.investorgain.com/gmp/dasra-healthcare-ipo/1680/");
        assert!(!rows[1].is_sme);
        assert_eq!(rows[1].close, NaiveDate::from_ymd_opt(2026, 12, 24));
    }

    #[test]
    fn parses_gmp_from_meta_description() {
        let html = r#"<html><head><meta name="description" content="Carlsberg India  IPO Latest GMP Today is &#8377;98. Check Live Grey Market Premium"/></head></html>"#;
        assert_eq!(parse_gmp_from_html(html), Some(98.0));

        let html = r#"<html><head><meta name="description" content="Sagar Defence Engineering IPO Latest GMP Today is ₹26.5. Check Live"/></head></html>"#;
        assert_eq!(parse_gmp_from_html(html), Some(26.5));

        let html = r#"<html><head><meta name="description" content="Paptech Corp  IPO Latest GMP Today is ₹0. Check Live"/></head></html>"#;
        assert_eq!(parse_gmp_from_html(html), Some(0.0));

        assert_eq!(parse_gmp_from_html("<html><head></head></html>"), None);
    }

    #[test]
    fn resolves_year_around_new_year() {
        let dec = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        assert_eq!(parse_day_month("24-Dec", dec), NaiveDate::from_ymd_opt(2026, 12, 24));
        assert_eq!(parse_day_month("02-Jan", dec), NaiveDate::from_ymd_opt(2027, 1, 2));

        let jan = NaiveDate::from_ymd_opt(2027, 1, 3).unwrap();
        assert_eq!(parse_day_month("28-Dec", jan), NaiveDate::from_ymd_opt(2026, 12, 28));
        assert_eq!(parse_day_month("05-Jan", jan), NaiveDate::from_ymd_opt(2027, 1, 5));
        assert_eq!(parse_day_month("", jan), None);
    }

    #[test]
    fn json_object_scan_ignores_braces_in_strings() {
        let buf = r#"xx{"a":"} not the end {","b":{"c":1}}yy"#;
        let obj = find_json_object(buf, 0).unwrap();
        assert_eq!(obj, r#"{"a":"} not the end {","b":{"c":1}}"#);
    }
}
