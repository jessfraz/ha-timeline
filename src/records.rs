//! Project the small, read-only part of sister apps' APIs the timeline needs.
use crate::{
    ha::{Home, parse_time},
    model::{Delivery, Options, Task, trim_text, valid_id},
    store::Store,
};
use anyhow::{Result, ensure};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
struct Page<T> {
    items: Vec<T>,
    next_page: Option<String>,
}
#[derive(Deserialize)]
struct Shipment {
    id: Uuid,
    direction: String,
    status: String,
    archived: bool,
    title: Option<String>,
    merchant: Option<String>,
    tracking: Tracking,
    carrier_tracking: Option<Carrier>,
}
#[derive(Deserialize)]
struct Tracking {
    carrier: String,
}
#[derive(Deserialize)]
struct Carrier {
    delivered_at: Option<String>,
    #[serde(default)]
    events: Vec<Scan>,
}
#[derive(Deserialize)]
struct Scan {
    status: Option<String>,
    tracking_location: Option<Location>,
}
#[derive(Deserialize)]
struct Location {
    zip: Option<String>,
    city: Option<String>,
    state: Option<String>,
}
fn normalized(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
enum Match {
    Area,
    Other,
    Unknown,
}
impl Location {
    // A carrier may know a postal code, a city, neither, or both. Never
    // persist the destination, and do not assume the shipping account is
    // dedicated to this household.
    fn compare(&self, o: &Options) -> Match {
        if !o.package_postcodes.is_empty()
            && let Some(zip) = self.zip.as_deref().map(postcode).filter(|x| !x.is_empty())
        {
            return if o.package_postcodes.iter().any(|p| postcode(p) == zip) {
                Match::Area
            } else {
                Match::Other
            };
        }
        if o.package_localities.is_empty() {
            return Match::Unknown;
        }
        let region = self.state.as_deref().map(normalized).unwrap_or_default();
        let city = self.city.as_deref().map(normalized).unwrap_or_default();
        if !o
            .package_localities
            .iter()
            .filter_map(|s| s.split_once(','))
            .any(|(c, r)| {
                (region.is_empty() || normalized(r) == region)
                    && (city.is_empty() || normalized(c) == city)
            })
        {
            return Match::Other;
        }
        if !region.is_empty() && !city.is_empty() {
            Match::Area
        } else {
            Match::Unknown
        }
    }
}
fn postcode(s: &str) -> String {
    s.split('-')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}
impl Shipment {
    fn delivery(self, options: &Options, start: i64, end: i64) -> Option<Delivery> {
        if self.direction != "inbound" || self.status != "delivered" || self.archived {
            return None;
        }
        let parts = self.carrier_tracking?;
        let at = parse_time(parts.delivered_at.as_deref()?)?;
        if !(start..end).contains(&at) {
            return None;
        }
        let location_match = match parts
            .events
            .iter()
            .rev()
            .find(|s| s.status.as_deref() == Some("delivered"))
            .and_then(|s| s.tracking_location.as_ref())
            .map(|v| v.compare(options))
            .unwrap_or(Match::Unknown)
        {
            Match::Other => return None,
            Match::Area => true,
            Match::Unknown => false,
        };
        let name = self
            .title
            .filter(|t| !t.trim().is_empty())
            .or(self.merchant)
            .unwrap_or_else(|| "Parcel".to_owned());
        Some(Delivery {
            id: self.id.to_string(),
            at,
            title: trim_text(&name, 100),
            carrier: trim_text(&self.tracking.carrier, 24),
            location_match,
        })
    }
}
fn next(base: &str, token: &str) -> Result<String> {
    ensure!(token.len() <= 2048, "invalid page cursor");
    let s = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("page_token", token)
        .finish();
    Ok(format!("{base}&{s}"))
}
pub async fn deliveries(
    home: &Home,
    db: &Store,
    options: &Options,
    from: i64,
    to: i64,
) -> Result<()> {
    let base = format!(
        "packages/v1/packages?direction=inbound&status=delivered&limit=100&sort=delivered&delivered_after={from}&delivered_before={to}"
    );
    let mut path = base.clone();
    let mut rows = vec![];
    for _ in 0..30 {
        let p: Page<Shipment> = home.read(&path).await?;
        rows.extend(
            p.items
                .into_iter()
                .filter_map(|s| s.delivery(options, from, to)),
        );
        match p.next_page {
            None => return db.packages(from, &rows).await,
            Some(cursor) => path = next(&base, &cursor)?,
        }
    }
    anyhow::bail!("incomplete carrier history")
}

#[derive(Deserialize)]
struct Item {
    id: String,
    name: String,
    last_completion: Option<Receipt>,
}
#[derive(Deserialize)]
struct Receipt {
    completed_at: Option<String>,
}

pub async fn tasks(home: &Home, db: &Store, start: i64, end: i64) -> Result<()> {
    let base = "home_maintenance/v1/items?limit=100";
    let mut path = base.to_owned();
    let mut rows = vec![];
    for _ in 0..30 {
        let p: Page<Item> = home.read(&path).await?;
        for item in p.items {
            if valid_id(&item.id)
                && let Some(at) = item
                    .last_completion
                    .and_then(|x| parse_time(&x.completed_at?))
                && (start..end).contains(&at)
            {
                rows.push(Task {
                    id: item.id,
                    at,
                    title: trim_text(&item.name, 100),
                })
            }
        }
        match p.next_page {
            None => return db.complete(&rows).await,
            Some(c) => path = next(base, &c)?,
        }
    }
    anyhow::bail!("incomplete maintenance history")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn actual_inbound_only() {
        let options = Options {
            package_postcodes: vec!["12345".into()],
            package_localities: vec!["Pine Valley, XX".into()],
            ..Options::default()
        };
        let mut s = json!({"id":Uuid::nil(),"direction":"inbound","archived":false,"title":"Cat food","status":"delivered","tracking":{"carrier":"Post"},
          "carrier_tracking":{"events":[{"status":"delivered","tracking_location":{"zip":"12345-6000"}}],"estimated_delivery_at":"2021-01-01T00:00:00Z"}});
        let project = |v: &serde_json::Value| {
            serde_json::from_value::<Shipment>(v.clone())
                .unwrap()
                .delivery(&options, 10, 2_000_000_000)
        };
        assert!(project(&s).is_none());
        s["carrier_tracking"]["delivered_at"] = json!("2021-01-01T12:00:00Z");
        assert!(project(&s).unwrap().location_match);
        s["carrier_tracking"]["events"][0]["tracking_location"]["zip"] = json!("65432");
        assert!(project(&s).is_none());
        s["carrier_tracking"]["events"][0]["tracking_location"] =
            json!({"city":"Other Town","state":"XX"});
        assert!(project(&s).is_none());
        s["carrier_tracking"]["events"][0]["tracking_location"] =
            json!({"city":" PINE  VALLEY ","state":"xx"});
        assert!(project(&s).unwrap().location_match);
        s["carrier_tracking"]["events"][0]["tracking_location"] =
            json!({"city":"Pine Valley","state":"XY"});
        assert!(project(&s).is_none());
        s["carrier_tracking"]["events"][0]["tracking_location"] = json!({"city":"Pine Valley"});
        assert!(!project(&s).unwrap().location_match);
        s["carrier_tracking"]["events"] = json!([]);
        assert!(!project(&s).unwrap().location_match);
        s["direction"] = json!("outbound");
        assert!(project(&s).is_none());
    }
}
