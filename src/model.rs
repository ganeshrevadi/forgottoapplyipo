use chrono::NaiveDate;

/// A single IPO that is closing on the day being checked.
#[derive(Debug, Clone, Default)]
pub struct Ipo {
    pub name: String,
    pub is_sme: bool,
    pub closes_on: Option<NaiveDate>,
    /// Current grey market premium in rupees per share.
    pub gmp: Option<f64>,
    pub price_min: Option<f64>,
    pub price_max: Option<f64>,
    pub lot_size: Option<u64>,
    /// Overall subscription multiple, if known.
    pub subscription: Option<f64>,
    /// Primary link to open (prefers Groww's IPO page).
    pub url: Option<String>,
    pub investorgain_url: Option<String>,
}

impl Ipo {
    /// Stable identity used for de-duplication and notification state.
    pub fn key(&self) -> String {
        name_key(&self.name)
    }

    /// Whether this IPO clears an optional minimum GMP percentage filter.
    /// An IPO whose GMP is unknown passes, so a temporary data problem never
    /// hides a listing from you.
    pub fn meets_min_gmp_percent(&self, min_percent: Option<f64>) -> bool {
        match (min_percent, self.gmp_percent()) {
            (Some(min), Some(pct)) => pct >= min,
            _ => true,
        }
    }

    /// GMP as a percentage of the upper end of the price band.
    pub fn gmp_percent(&self) -> Option<f64> {
        match (self.gmp, self.price_max.filter(|p| *p > 0.0)) {
            (Some(g), Some(p)) => Some(g / p * 100.0),
            _ => None,
        }
    }
}

const STOP_WORDS: &[&str] = &["ltd", "limited", "ipo", "the", "and", "pvt", "private"];

fn stem(token: &str) -> String {
    match token {
        "industries" => "industry".to_string(),
        "technologies" => "technology".to_string(),
        _ => {
            if token.len() > 3 && token.ends_with('s') && !token.ends_with("ss") {
                token[..token.len() - 1].to_string()
            } else {
                token.to_string()
            }
        }
    }
}

/// Normalised, stemmed tokens for a company name. Used to match the same IPO
/// across Groww and InvestorGain even when spelling differs slightly
/// (e.g. "Alps Digital Device" vs "Alps Digital Devices").
pub fn name_tokens(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in name.split(|c: char| !c.is_alphanumeric()) {
        let lower = raw.to_lowercase();
        if lower.is_empty() || STOP_WORDS.contains(&lower.as_str()) {
            continue;
        }
        out.push(stem(&lower));
    }
    out.sort();
    out.dedup();
    out
}

pub fn name_key(name: &str) -> String {
    name_tokens(name).join(" ")
}

/// Loose comparison of two company names, tolerant of plurals, suffixes and
/// partial names like "Oravel Stays (OYO)" vs "OYO".
pub fn same_ipo(a: &str, b: &str) -> bool {
    let ta = name_tokens(a);
    let tb = name_tokens(b);
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    if ta == tb {
        return true;
    }
    let (short, long) = if ta.len() <= tb.len() { (&ta, &tb) } else { (&tb, &ta) };
    if short.iter().all(|t| long.contains(t)) {
        return true;
    }
    let ja = ta.concat();
    let jb = tb.concat();
    ja.len().min(jb.len()) >= 4 && (ja.contains(&jb) || jb.contains(&ja))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_across_sources() {
        assert!(same_ipo("Alps Digital Device", "Alps Digital Devices"));
        assert!(same_ipo("Dasra Healthcare", "Dasra Healthcare IPO"));
        assert!(same_ipo("Sagar Defence Engineering", "Sagar Defence Engineering Limited"));
        assert!(same_ipo("Oravel Stays (OYO)", "OYO"));
        assert!(same_ipo("Meta Tech Ventures", "Meta Tech Ventures"));
        assert!(!same_ipo("Svatantra Microfin", "Sillverton Industries"));
        assert!(!same_ipo("Carlsberg India", "Anjali Labtech"));
        assert!(!same_ipo("", "OYO"));
    }

    #[test]
    fn filters_on_min_gmp_percent() {
        let ipo = |gmp, price_max| Ipo { gmp, price_max, ..Default::default() };
        // 15% of ₹100 = ₹15
        assert!(!ipo(Some(14.99), Some(100.0)).meets_min_gmp_percent(Some(15.0)));
        assert!(ipo(Some(15.0), Some(100.0)).meets_min_gmp_percent(Some(15.0)));
        assert!(ipo(Some(20.0), Some(100.0)).meets_min_gmp_percent(Some(15.0)));
        // Filter disabled, unknown GMP or unknown price band: keep.
        assert!(ipo(Some(1.0), Some(100.0)).meets_min_gmp_percent(None));
        assert!(ipo(None, Some(100.0)).meets_min_gmp_percent(Some(15.0)));
        assert!(ipo(Some(20.0), None).meets_min_gmp_percent(Some(15.0)));
    }

    #[test]
    fn gmp_percent_uses_upper_band() {
        let ipo = Ipo { gmp: Some(26.5), price_max: Some(98.0), ..Default::default() };
        assert!((ipo.gmp_percent().unwrap() - 27.0408).abs() < 0.01);
        let ipo_zero = Ipo { gmp: Some(10.0), price_max: Some(0.0), ..Default::default() };
        assert!(ipo_zero.gmp_percent().is_none());
    }
}
