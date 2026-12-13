use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const DAY: u64 = 86_400_000;
pub const INTERVAL: u64 = 15_000;
pub const POSITIVE_TTL: u64 = DAY;
pub const NEGATIVE_TTL: u64 = 3_600_000;
pub const DAILY_BUDGET: u16 = 500;
pub const LEASE: u64 = 30_000;
pub const MAX_HASH_FILE: u64 = 512 * 1024 * 1024;
pub const MAX_UPLOAD: u64 = 200 * 1024 * 1024;
pub const DIRECT_UPLOAD: u64 = 32 * 1024 * 1024;
pub const UPLOAD_DEADLINE: u64 = 15 * 60_000;
pub const CONFIRMATION_WINDOW: u64 = 120_000;
pub const MAX_CACHE: usize = 10_000;
pub const CACHE_PAGES: usize = 64;
pub const PAGE_CAPACITY: usize = 160;
const MAX_DATE: u64 = 253_402_300_799;
const STAT_KEYS: [&str; 8] = [
    "harmless",
    "type-unsupported",
    "suspicious",
    "confirmed-timeout",
    "timeout",
    "failure",
    "malicious",
    "undetected",
];

pub fn valid_sha(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Analysis {
    pub date: u64,
    stats: [u32; 8],
    /// VirusTotal reported verdict categories this version does not know; never show such a report as clean.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unrecognised: bool,
}

impl Analysis {
    pub fn parse(stats: &Value, date: u64) -> Option<Self> {
        let stats = stats.as_object()?;
        if stats.is_empty() || date > MAX_DATE {
            return None;
        }
        let mut counts = [0; 8];
        let mut known = false;
        let mut unrecognised = false;
        for (name, value) in stats {
            // VirusTotal may add verdict categories; count the known ones rather than reject the report.
            let Some(index) = STAT_KEYS.iter().position(|key| key == name) else {
                unrecognised |= value.as_u64().is_some_and(|count| count > 0);
                continue;
            };
            let count = value.as_u64()?.min(u64::from(u32::MAX));
            if count > 100_000 {
                return None;
            }
            counts[index] = count as u32;
            known = true;
        }
        known.then_some(Self {
            date,
            stats: counts,
            unrecognised,
        })
    }

    /// True when engines answered in categories this version cannot classify.
    pub fn partial(self) -> bool {
        self.unrecognised
    }

    pub fn counts(self) -> (u64, u64, bool) {
        let suspicious = u64::from(self.stats[2]);
        let malicious = u64::from(self.stats[6]);
        (
            suspicious + malicious,
            self.stats.into_iter().map(u64::from).sum(),
            malicious > 0,
        )
    }

    fn valid(self) -> bool {
        self.date <= MAX_DATE && self.stats.iter().all(|&n| n <= 100_000)
    }
}

pub fn lookup_report(body: &str, sha: &str) -> Option<Analysis> {
    #[derive(Deserialize)]
    struct Attributes {
        #[serde(default, deserialize_with = "present_sha")]
        sha256: Option<String>,
        last_analysis_stats: Value,
        last_analysis_date: u64,
    }
    #[derive(Deserialize)]
    struct Data {
        id: String,
        attributes: Attributes,
    }
    #[derive(Deserialize)]
    struct Response {
        data: Data,
    }

    fn present_sha<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
        String::deserialize(de).map(Some)
    }

    let Data { id, attributes } = serde_json::from_str::<Response>(body).ok()?.data;
    if id != sha
        || attributes
            .sha256
            .as_deref()
            .is_some_and(|value| value != sha)
    {
        return None;
    }
    Analysis::parse(
        &attributes.last_analysis_stats,
        attributes.last_analysis_date,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub fetched: u64,
    pub analysis: Option<Analysis>,
}

impl Record {
    pub fn expires(self) -> u64 {
        self.fetched.saturating_add(if self.analysis.is_some() {
            POSITIVE_TTL
        } else {
            NEGATIVE_TTL
        })
    }

    pub fn fresh(self, now: u64) -> bool {
        now < self.expires()
    }
}

pub type Records = BTreeMap<String, Record>;

pub fn page_key(page: usize) -> String {
    format!("cache-{page:02}")
}

pub fn parse_page(key: &str) -> Option<usize> {
    let suffix = key.strip_prefix("cache-")?;
    let page = suffix.parse::<usize>().ok()?;
    (suffix.len() == 2 && page < CACHE_PAGES && key == page_key(page)).then_some(page)
}

pub fn decode_page(value: Value) -> Records {
    let mut records: Records = serde_json::from_value(value).unwrap_or_default();
    records.retain(|sha, record| valid_sha(sha) && record.analysis.is_none_or(Analysis::valid));
    while records.len() > PAGE_CAPACITY {
        records.pop_first();
    }
    records
}

/// The explicit slot cap guarantees both the original 10,000-report capacity and the
/// host's per-document limit, even if all requested hashes share a prefix.
pub struct Cache {
    pages: [Records; CACHE_PAGES],
    index: BTreeMap<String, usize>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            pages: std::array::from_fn(|_| Records::new()),
            index: BTreeMap::new(),
        }
    }
}

impl Cache {
    pub fn get(&self, sha: &str) -> Option<Record> {
        self.pages[*self.index.get(sha)?].get(sha).copied()
    }

    pub fn replace(&mut self, page: usize, records: Records) {
        for sha in self.pages[page].keys() {
            if self.index.get(sha) == Some(&page) {
                self.index.remove(sha);
            }
        }
        self.pages[page] = records;
        for (sha, record) in &self.pages[page] {
            if self
                .index
                .get(sha)
                .and_then(|&other| self.pages[other].get(sha))
                .is_none_or(|old| record.fetched >= old.fetched)
            {
                self.index.insert(sha.clone(), page);
            }
        }
    }

    /// At capacity a new report takes the expired-first, then oldest record's slot.
    pub fn slot(&self, sha: &str, now: u64) -> (usize, Option<String>) {
        if let Some(&page) = self.index.get(sha) {
            return (page, None);
        }
        if self.index.len() < MAX_CACHE
            && let Some(page) = self
                .pages
                .iter()
                .position(|entries| entries.len() < PAGE_CAPACITY)
        {
            return (page, None);
        }
        let victim = self
            .index
            .iter()
            .filter_map(|(sha, &page)| {
                let record = self.pages[page].get(sha)?;
                Some((record.fresh(now), record.fetched, sha, page))
            })
            .min();
        victim.map_or((0, None), |(_, _, sha, page)| (page, Some(sha.clone())))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub day: u64,
    pub used: u16,
    pub next_request: u64,
    pub cooldown: u64,
    pub leases: BTreeMap<String, u64>,
}

impl Budget {
    pub fn decode(value: Value) -> Option<Self> {
        if value.is_null() {
            return Some(Self::default());
        }
        let value: Self = serde_json::from_value(value).ok()?;
        (value.used <= DAILY_BUDGET
            && value.leases.len() <= 8
            && value.leases.keys().all(|sha| valid_sha(sha)))
        .then_some(value)
    }

    pub fn claim(mut self, now: u64, sha: Option<&str>) -> Result<(Self, Option<u64>), u64> {
        let today = now / DAY;
        if today > self.day {
            self.day = today;
            self.used = 0;
        }
        self.leases.retain(|_, expires| *expires > now);
        let mut eligible = self.next_request.max(self.cooldown);
        if self.used >= DAILY_BUDGET {
            eligible = eligible.max(self.day.saturating_add(1).saturating_mul(DAY));
        }
        if let Some(expiry) = sha.and_then(|sha| self.leases.get(sha)) {
            eligible = eligible.max(*expiry);
        }
        if eligible > now {
            return Err(eligible);
        }
        self.next_request = now.saturating_add(INTERVAL);
        self.used += 1;
        let lease = sha.map(|sha| {
            let expiry = now.saturating_add(LEASE);
            self.leases.insert(sha.to_owned(), expiry);
            expiry
        });
        Ok((self, lease))
    }

    pub fn release(&mut self, sha: &str, lease: u64) {
        if self.leases.get(sha) == Some(&lease) {
            self.leases.remove(sha);
        }
    }
}

pub fn retry_after(value: &str, now: u64) -> u64 {
    let delay = value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite())
        .or_else(|| {
            httpdate::parse_http_date(value.trim())
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|at| at.as_secs_f64() - now as f64 / 1_000.0)
        })
        .unwrap_or(60.0)
        .clamp(15.0, 86_400.0);
    (delay * 1_000.0).ceil() as u64
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{} KiB", bytes.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn validates_report_identity_stats_and_date() {
        let valid = json!({"data":{"id":SHA,"attributes":{"last_analysis_stats":{"malicious":1,"undetected":69},"last_analysis_date":5}}});
        assert_eq!(
            lookup_report(&valid.to_string(), SHA).unwrap().counts(),
            (1, 70, true)
        );
        for (field, invalid) in [
            ("sha256", json!("different")),
            ("last_analysis_stats", json!({"other":1})),
            ("last_analysis_stats", json!({"malicious":100_001})),
            ("last_analysis_date", json!(MAX_DATE + 1)),
        ] {
            let mut invalid_payload = valid.clone();
            invalid_payload["data"]["attributes"][field] = invalid;
            assert!(lookup_report(&invalid_payload.to_string(), SHA).is_none());
        }
    }

    #[test]
    fn new_verdict_categories_keep_the_report_but_mark_it_partial() {
        let report = json!({"data":{"id":SHA,"attributes":{"last_analysis_stats":
            {"malicious":2,"undetected":60,"future-category":7},"last_analysis_date":5}}});
        let analysis = lookup_report(&report.to_string(), SHA).unwrap();
        assert_eq!(analysis.counts(), (2, 62, true));
        assert!(analysis.partial());
        // Only an unknown category reporting engines: counted engines say clean, but it is not shown as clean.
        let unclassified = Analysis::parse(&json!({"undetected":60,"malicious-v2":3}), 5).unwrap();
        assert_eq!(unclassified.counts(), (0, 60, false));
        assert!(unclassified.partial());
        assert!(
            !Analysis::parse(&json!({"undetected":60,"future-category":0}), 5)
                .unwrap()
                .partial()
        );
        // Cache records written before the flag existed still load, as fully classified.
        let old: Analysis =
            serde_json::from_value(json!({"date":5,"stats":[1,0,0,0,0,0,0,9]})).unwrap();
        assert!(!old.partial());
    }

    #[test]
    fn positive_and_negative_reports_expire_at_the_original_thresholds() {
        let not_found = Record {
            fetched: DAY,
            analysis: None,
        };
        let success = Record {
            analysis: Analysis::parse(&json!({"harmless":1}), 5),
            ..not_found
        };
        assert!(not_found.fresh(DAY + NEGATIVE_TTL - 1));
        assert!(!not_found.fresh(DAY + NEGATIVE_TTL));
        assert!(success.fresh(DAY + POSITIVE_TTL - 1));
        assert!(!success.fresh(DAY + POSITIVE_TTL));
    }

    #[test]
    fn durable_budget_preserves_spacing_daily_cap_cooldown_and_owned_lease() {
        let start = 5 * DAY;
        let (mut state, lease) = Budget::default().claim(start, Some(SHA)).unwrap();
        let encoded = serde_json::to_value(&state).unwrap();
        assert_eq!(Budget::decode(encoded), Some(state.clone()));
        assert_eq!(
            state.clone().claim(start + INTERVAL - 1, None),
            Err(start + INTERVAL)
        );
        assert_eq!(
            state.clone().claim(start + INTERVAL, Some(SHA)),
            Err(start + LEASE)
        );
        state.release(SHA, 4);
        assert_eq!(state.leases[SHA], start + LEASE);
        state.release(SHA, lease.unwrap());
        for i in 1..u64::from(DAILY_BUDGET) {
            state = state.claim(start + i * INTERVAL, None).unwrap().0;
        }
        assert_eq!(
            state
                .clone()
                .claim(start + u64::from(DAILY_BUDGET) * INTERVAL, None),
            Err(start + DAY)
        );
        state.cooldown = start + DAY + 55_000;
        assert_eq!(
            state.clone().claim(start + DAY, None),
            Err(start + DAY + 55_000)
        );
        assert_eq!(state.claim(start + DAY + 55_000, None).unwrap().0.used, 1);
        assert_eq!(retry_after("invalid", start), 60_000);
        assert_eq!(retry_after("1", start), INTERVAL);
        assert_eq!(retry_after("999999", start), DAY);
    }

    #[test]
    fn cache_reserves_ten_thousand_slots_and_evicts_expired_first() {
        let mut cache = Cache::default();
        let mut used = 0;
        for page in 0..CACHE_PAGES {
            let mut rows = Records::new();
            for _ in 0..PAGE_CAPACITY {
                if used == MAX_CACHE {
                    break;
                }
                let key = format!("{used:064x}");
                rows.insert(
                    key,
                    Record {
                        fetched: if used == 1 { 1 } else { DAY },
                        analysis: None,
                    },
                );
                used += 1;
            }
            cache.replace(page, rows);
        }
        assert_eq!(used, MAX_CACHE);
        assert_eq!(cache.slot(SHA, DAY + 1).1, Some(format!("{:064x}", 1)));
    }
}
