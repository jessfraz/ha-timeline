//! Only these projections are persisted. Never serialize HA state attributes,
//! trace payloads, signed URLs, user locations, or carrier responses.
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub entities: Vec<String>,
    pub wildlife_cameras: Vec<String>,
    pub delivery_cameras: Vec<String>,
    pub replay_cameras: Vec<String>,
    pub package_postcodes: Vec<String>,
    pub package_localities: Vec<String>,
    pub packages: bool,
    pub maintenance: bool,
    pub classify: bool,
    pub country: String,
    pub region: String,
    pub days: u16,
    pub history_days: u16,
    pub presence: String,
    pub weather: String,
    pub temperature: String,
    pub observation: String,
    pub wind: String,
    pub precipitation: String,
    pub air_quality: String,
    pub import_meter: String,
    pub rack_power: String,
    pub rare_notify: String,
    pub rare_species: Vec<String>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            entities: vec![],
            wildlife_cameras: vec![],
            delivery_cameras: vec![],
            replay_cameras: vec![],
            package_postcodes: vec![],
            package_localities: vec![],
            packages: false,
            maintenance: false,
            classify: false,
            country: String::new(),
            region: String::new(),
            days: 7,
            history_days: 30,
            presence: String::new(),
            weather: String::new(),
            temperature: String::new(),
            observation: String::new(),
            wind: String::new(),
            precipitation: String::new(),
            air_quality: String::new(),
            import_meter: String::new(),
            rack_power: String::new(),
            rare_notify: String::new(),
            rare_species: vec![],
        }
    }
}
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
pub fn entity_id(s: &str) -> bool {
    s.split_once('.')
        .is_some_and(|(a, b)| valid_id(a) && valid_id(b))
}
impl Options {
    pub fn load(p: &Path) -> Result<Self> {
        let o: Self =
            serde_json::from_slice(&std::fs::read(p)?).context("Check Timeline options")?;
        o.validate()?;
        Ok(o)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=31).contains(&self.days) && (self.days..=365).contains(&self.history_days),
            "Invalid history range"
        );
        ensure!(
            self.entities.len() <= 120 && self.cameras().len() <= 48,
            "Too many sources"
        );
        ensure!(
            self.entities.iter().all(|s| entity_id(s)
                && s.split_once('.').is_some_and(|(d, _)| matches!(
                    d,
                    "binary_sensor"
                        | "cover"
                        | "event"
                        | "lock"
                        | "light"
                        | "climate"
                        | "switch"
                        | "valve"
                        | "alarm_control_panel"
                        | "vacuum"
                        | "fan"
                        | "siren"
                        | "sun"
                        | "weather"
                        | "media_player"
                ))),
            "Use discrete entities only"
        );
        ensure!(
            self.cameras()
                .iter()
                .all(|s| entity_id(s) && s.starts_with("camera.")),
            "Check camera entity IDs"
        );
        for (s, prefix) in [
            (&self.presence, "person."),
            (&self.weather, "weather."),
            (&self.temperature, "sensor."),
            (&self.wind, "sensor."),
            (&self.observation, "sensor."),
            (&self.air_quality, "sensor."),
            (&self.import_meter, "sensor."),
            (&self.rack_power, "sensor."),
            (&self.precipitation, "sensor."),
            (&self.rare_notify, "notify.mobile_app_"),
        ] {
            ensure!(
                s.is_empty() || (entity_id(s) && s.starts_with(prefix)),
                "Check source domains"
            );
        }
        ensure!(
            (self.country.is_empty()
                || (self.country.len() == 3
                    && self.country.bytes().all(|b| b.is_ascii_uppercase())))
                && (self.region.is_empty()
                    || (self.country == "USA"
                        && self.region.len() == 2
                        && self.region.bytes().all(|b| b.is_ascii_uppercase()))),
            "Check SpeciesNet region"
        );
        ensure!(
            self.package_localities.iter().all(|s| {
                s.split_once(',').is_some_and(|(city, region)| {
                    !city.trim().is_empty() && !region.trim().is_empty()
                })
            }),
            "Use city, region for package localities"
        );
        Ok(())
    }
    pub fn cameras(&self) -> BTreeSet<&str> {
        self.wildlife_cameras
            .iter()
            .chain(&self.delivery_cameras)
            .chain(&self.replay_cameras)
            .map(String::as_str)
            .collect()
    }
    pub fn tracked(&self) -> Vec<String> {
        let mut ids = self.entities.clone();
        for extra in [&self.presence, &self.weather] {
            if !extra.is_empty() && !ids.contains(extra) {
                ids.push(extra.clone());
            }
        }
        ids
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct Camera {
    pub entity: String,
    pub name: String,
    pub area: String,
    pub wildlife: bool,
    pub delivery: bool,
    pub replay: bool,
    #[serde(skip)]
    pub nvr: String,
    #[serde(skip)]
    pub device: String,
    #[serde(skip)]
    pub folder: String,
    #[serde(skip)]
    pub signal: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, sqlx::FromRow)]
pub struct Change {
    pub source: String,
    pub name: String,
    pub area: String,
    pub at: i64,
    pub value: String,
    pub seed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, sqlx::FromRow)]
pub struct Delivery {
    pub id: String,
    pub at: i64,
    pub title: String,
    pub carrier: String,
    pub location_match: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, sqlx::FromRow)]
pub struct Task {
    pub id: String,
    pub at: i64,
    pub title: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, sqlx::FromRow)]
pub struct Clip {
    pub id: String,
    pub camera: String,
    pub at: i64,
    pub duration: i64,
    pub kind: String,
    pub label: Option<String>,
    pub score: Option<f64>,
    pub count: Option<i64>,
    pub status: String,
    pub correction: Option<String>,
    pub favorite: bool,
    pub preview: bool,
}
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Source {
    pub id: String,
    pub camera: String,
    pub nvr: String,
    pub event: String,
    pub at: i64,
    pub status: String,
    pub kind: String,
    pub favorite: bool,
}
#[derive(Debug, Clone)]
pub struct Detection {
    pub camera: String,
    pub nvr: String,
    pub event: String,
    pub at: i64,
    pub duration: i64,
    pub kind: String,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, Default, Debug)]
pub struct FeedState {
    pub updated: Option<i64>,
    pub problem: Option<String>,
}
impl FeedState {
    pub fn success(&mut self) {
        self.updated = Some(now());
        self.problem = None
    }
    pub fn failed(&mut self, msg: &str) {
        self.problem = Some(msg.to_owned())
    }
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, Default, Debug)]
pub struct Status {
    pub history: FeedState,
    pub cameras: FeedState,
    pub labels: FeedState,
    pub packages: FeedState,
    pub maintenance: FeedState,
    pub live: FeedState,
    pub forecasts: FeedState,
    pub energy: FeedState,
    pub pending: usize,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, Default, Debug)]
pub struct Overview {
    pub now: i64,
    pub timezone: String,
    pub history_days: u16,
    pub camera_days: u16,
    pub status: Status,
    pub changes: Vec<Change>,
    pub clips: Vec<Clip>,
    pub cameras: Vec<Camera>,
    pub deliveries: Vec<Delivery>,
    pub tasks: Vec<Task>,
    pub walk: Option<crate::insights::Walk>,
    pub energy: Option<crate::insights::Energy>,
    pub presence: String,
    pub classify: bool,
    pub packages: bool,
    pub maintenance: bool,
    pub realtime: Vec<String>,
}
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
pub fn trim_text(s: &str, limit: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}
