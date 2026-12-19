use chrono::NaiveDate;

use crate::model::Ipo;
use crate::notify::Notification;

/// Build the phone notification for one IPO closing today.
pub fn format_ipo(ipo: &Ipo) -> Notification {
    let mut lines: Vec<String> = Vec::new();

    match ipo.gmp {
        Some(gmp) => match ipo.gmp_percent() {
            Some(pct) => lines.push(format!("GMP: ₹{} ({:+.1}%)", money(gmp), pct)),
            None => lines.push(format!("GMP: ₹{}", money(gmp))),
        },
        None => lines.push("GMP: not available right now".to_string()),
    }

    lines.push(format!("Price band: {}", price_band(ipo)));

    if let Some(lot) = ipo.lot_size {
        let price = ipo.price_max.or(ipo.price_min);
        match price {
            Some(p) => lines.push(format!(
                "Lot: {} shares (min investment ≈ ₹{})",
                group_thousands(lot),
                money(p * lot as f64)
            )),
            None => lines.push(format!("Lot: {} shares", group_thousands(lot))),
        }
    }

    if let Some(sub) = ipo.subscription {
        lines.push(format!("Subscribed: {sub:.2}x so far"));
    }

    let day_text = match ipo.closes_on {
        Some(d) => d.format("%-d %b %Y").to_string(),
        None => "today".to_string(),
    };
    lines.push(format!("Last day to apply: {day_text} (cutoff 5:00 PM IST)"));

    if let Some(url) = ipo.url.as_ref().or(ipo.investorgain_url.as_ref()) {
        lines.push(String::new());
        lines.push(url.clone());
    }

    let kind = if ipo.is_sme { "SME" } else { "Mainboard" };
    let has_gmp = ipo.gmp.is_some_and(|g| g > 0.0);

    Notification {
        title: format!("Closing today: {} ({kind})", ipo.name),
        body: lines.join("\n"),
        click: ipo.url.clone().or_else(|| ipo.investorgain_url.clone()),
        tags: vec![if has_gmp { "moneybag" } else { "calendar" }.to_string()],
    }
}

pub fn format_empty_day(day: NaiveDate, min_gmp_percent: Option<f64>) -> Notification {
    let date = day.format("%-d %b %Y");
    match min_gmp_percent {
        Some(min) => Notification {
            title: "No IPOs above your GMP filter today".to_string(),
            body: format!(
                "No IPO closing on {date} has a GMP of {min:.0}% or more (or none is open)."
            ),
            click: None,
            tags: vec!["white_check_mark".to_string()],
        },
        None => Notification {
            title: "No IPOs closing today".to_string(),
            body: format!("No open IPOs are scheduled to close on {date}."),
            click: None,
            tags: vec!["white_check_mark".to_string()],
        },
    }
}

pub fn format_test() -> Notification {
    Notification {
        title: "forgottoapplyipo test".to_string(),
        body: "If you can read this on your phone, notifications are set up correctly.".to_string(),
        click: None,
        tags: vec!["white_check_mark".to_string()],
    }
}

fn price_band(ipo: &Ipo) -> String {
    match (ipo.price_min, ipo.price_max) {
        (Some(min), Some(max)) if (max - min).abs() > 0.005 => {
            format!("₹{} – ₹{}", money(min), money(max))
        }
        (_, Some(max)) => format!("₹{}", money(max)),
        (Some(min), _) => format!("₹{}", money(min)),
        _ => "n/a".to_string(),
    }
}

/// Format a rupee amount: up to 2 decimals, trailing zeros trimmed, thousands grouped.
pub fn money(value: f64) -> String {
    let cents = (value.abs() * 100.0).round() as u64;
    let whole = cents / 100;
    let frac = cents % 100;
    let mut out = group_thousands(whole);
    if frac > 0 {
        let f = format!("{frac:02}");
        out.push('.');
        out.push_str(f.trim_end_matches('0'));
    }
    if value < 0.0 && cents > 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_money() {
        assert_eq!(money(26.5), "26.5");
        assert_eq!(money(98.0), "98");
        assert_eq!(money(0.0), "0");
        assert_eq!(money(14994.0), "14,994");
        assert_eq!(money(1234.56), "1,234.56");
        assert_eq!(money(14.999), "15");
        assert_eq!(money(1200.05), "1,200.05");
        assert_eq!(money(-12.5), "-12.5");
    }

    #[test]
    fn builds_ipo_notification() {
        let ipo = Ipo {
            name: "Sagar Defence Engineering".to_string(),
            is_sme: false,
            closes_on: NaiveDate::from_ymd_opt(2026, 12, 17),
            gmp: Some(26.5),
            price_min: Some(98.0),
            price_max: Some(98.0),
            lot_size: Some(153),
            subscription: Some(0.47),
            url: Some("https://groww.in/ipo/sagar-defence-engineering-ipo".to_string()),
            investorgain_url: None,
        };
        let n = format_ipo(&ipo);
        assert_eq!(n.title, "Closing today: Sagar Defence Engineering (Mainboard)");
        assert!(n.body.contains("GMP: ₹26.5 (+27.0%)"), "body was:\n{}", n.body);
        assert!(n.body.contains("Price band: ₹98"));
        assert!(n.body.contains("Lot: 153 shares (min investment ≈ ₹14,994)"));
        assert!(n.body.contains("Subscribed: 0.47x so far"));
        assert!(n.body.contains("Last day to apply: 17 Dec 2026 (cutoff 5:00 PM IST)"));
        assert!(n.body.contains("https://groww.in/ipo/sagar-defence-engineering-ipo"));
        assert_eq!(n.click.as_deref(), Some("https://groww.in/ipo/sagar-defence-engineering-ipo"));
        assert_eq!(n.tags, vec!["moneybag"]);
    }

    #[test]
    fn handles_missing_gmp_and_price_range() {
        let ipo = Ipo {
            name: "Dasra Healthcare".to_string(),
            is_sme: true,
            closes_on: NaiveDate::from_ymd_opt(2026, 12, 17),
            gmp: None,
            price_min: Some(104.0),
            price_max: Some(110.0),
            lot_size: None,
            subscription: None,
            url: None,
            investorgain_url: Some("https://www.investorgain.com/gmp/dasra-healthcare-ipo/1680/".to_string()),
        };
        let n = format_ipo(&ipo);
        assert_eq!(n.title, "Closing today: Dasra Healthcare (SME)");
        assert!(n.body.contains("GMP: not available right now"));
        assert!(n.body.contains("Price band: ₹104 – ₹110"));
        assert!(!n.body.contains("Lot:"));
        assert_eq!(
            n.click.as_deref(),
            Some("https://www.investorgain.com/gmp/dasra-healthcare-ipo/1680/")
        );
        assert_eq!(n.tags, vec!["calendar"]);
    }

    #[test]
    fn builds_empty_day_notifications() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        let filtered = format_empty_day(day, Some(15.0));
        assert_eq!(filtered.title, "No IPOs above your GMP filter today");
        assert!(filtered.body.contains("19 Dec 2026"));
        assert!(filtered.body.contains("15%"));

        let plain = format_empty_day(day, None);
        assert_eq!(plain.title, "No IPOs closing today");
        assert!(plain.body.contains("No open IPOs"));
    }
}
