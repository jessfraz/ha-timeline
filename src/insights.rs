//! Read-only, explainable comparisons. Missing samples are never zero.
use crate::{
    ha::{Socket, States, parse_time, stamp},
    model::{Change, Options, now},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Timelike, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

#[derive(Clone, Serialize, Deserialize, JsonSchema, Debug)]
pub struct Walk {
    pub windows: Vec<Slot>,
    pub aqi: Option<i32>,
    pub live: bool,
    /// The station observation, not the time the app read the entity.
    pub observed_at: Option<i64>,
    pub unit: String,
    pub wind_unit: String,
}
impl Walk {
    pub fn expire_station(&mut self, at: i64) {
        if !fresh(self.observed_at, at) {
            self.live = false;
            self.observed_at = None;
            self.windows.retain(|w| !w.station);
        }
    }
}
fn fresh(observed_at: Option<i64>, at: i64) -> bool {
    observed_at.is_some_and(|t| (0..300).contains(&(at - t)))
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, Debug)]
pub struct Slot {
    pub at: i64,
    pub station: bool,
    pub temperature: f64,
    pub wind: f64,
    pub rain: bool,
    pub daylight: bool,
    pub condition: String,
    pub score: i32,
}
#[derive(Deserialize)]
struct Forecast {
    datetime: String,
    condition: String,
    temperature: Option<f64>,
    wind_speed: Option<f64>,
    precipitation: Option<f64>,
    precipitation_probability: Option<f64>,
}
#[derive(Deserialize)]
struct Weather {
    forecast: Vec<Forecast>,
}
#[derive(Deserialize)]
struct Reply {
    response: HashMap<String, Weather>,
}

fn fahrenheit(x: f64, u: &str) -> Option<f64> {
    match u {
        "°F" => Some(x),
        "°C" => Some(x * 1.8 + 32.),
        _ => None,
    }
}
fn mph(x: f64, u: &str) -> Option<f64> {
    match u {
        "mph" => Some(x),
        "km/h" => Some(x / 1.609344),
        "m/s" => Some(x * 2.23694),
        "kn" => Some(x * 1.15078),
        _ => None,
    }
}
fn rank(temp: f64, wind: f64, rain: bool, daylight: bool, condition: &str) -> i32 {
    let storm = matches!(
        condition,
        "lightning" | "lightning-rainy" | "exceptional" | "hail" | "pouring"
    );
    let points = (temp - 63.).abs() * 1.15 + (temp - 76.).max(0.) * 3.0 + (wind - 8.).max(0.) * 1.5;
    (100 - points.round() as i32
        - if rain { 40 } else { 0 }
        - if daylight { 0 } else { 24 }
        - if storm { 90 } else { 0 })
    .clamp(0, 100)
}
pub async fn walk(s: &mut Socket, st: &States, o: &Options) -> Result<Walk> {
    let current = now();
    let weather = st.get(&o.weather).context("no forecast")?;
    let unit = weather
        .attributes
        .temperature_unit
        .clone()
        .context("temperature units")?;
    let wind_unit = weather
        .attributes
        .wind_speed_unit
        .clone()
        .context("wind units")?;
    let mut r: Reply = s
        .request(
            "call_service",
            json!({"domain":"weather","service":"get_forecasts",
        "target":{"entity_id":o.weather},"service_data":{"type":"hourly"},"return_response":true}),
        )
        .await?;
    let rows = r
        .response
        .remove(&o.weather)
        .context("no hourly data")?
        .forecast;
    let solar = st.get("sun.sun").context("no sun state")?;
    let rise = solar
        .attributes
        .next_rising
        .as_deref()
        .and_then(parse_time)
        .context("sunrise")?;
    let set = solar
        .attributes
        .next_setting
        .as_deref()
        .and_then(parse_time)
        .context("sunset")?;
    let daylight = |t: i64| {
        if rise < set {
            t >= rise && t + 1800 <= set
        } else {
            t + 1800 <= set || t >= rise && t + 1800 <= set + 86400
        }
    };
    let aqi = st
        .get(&o.air_quality)
        .filter(|x| {
            parse_time(&x.last_updated).is_some_and(|t| (0..=3 * 3600).contains(&(current - t)))
        })
        .and_then(|v| v.number())
        .filter(|x| *x >= 0.)
        .map(|v| v.round() as i32);
    let observed_at = st.get(&o.observation).and_then(|x| parse_time(&x.state));
    let mut slots = vec![];
    let mut add =
        |at: i64, temperature: f64, wind: f64, rain: bool, condition: String, station: bool| {
            if let (Some(temp_f), Some(speed)) =
                (fahrenheit(temperature, &unit), mph(wind, &wind_unit))
            {
                let lit = daylight(at);
                let score = rank(temp_f, speed, rain, lit, &condition);
                slots.push(Slot {
                    at,
                    station,
                    temperature,
                    wind,
                    rain,
                    daylight: lit,
                    condition,
                    score,
                });
                true
            } else {
                false
            }
        };
    let mut live = false;
    if fresh(observed_at, current)
        && let (Some(t), Some(w), Some(p)) = (
            st.get(&o.temperature),
            st.get(&o.wind),
            st.get(&o.precipitation),
        )
        && t.attributes.unit_of_measurement.as_ref() == Some(&unit)
        && w.attributes.unit_of_measurement.as_ref() == Some(&wind_unit)
        && let (Some(t), Some(w), Some(p)) = (t.number(), w.number(), p.number())
    {
        live = add(current, t, w, p > 0., weather.state.clone(), true);
    }
    for row in rows {
        let (Some(t), Some(temp), Some(wind)) =
            (parse_time(&row.datetime), row.temperature, row.wind_speed)
        else {
            continue;
        };
        if t < current - 1800 || t > current + 86400 || live && t <= current + 600 {
            continue;
        }
        let wet = matches!(
            row.condition.as_str(),
            "rainy" | "pouring" | "lightning-rainy" | "snowy-rainy" | "snowy" | "hail"
        ) || row.precipitation.is_some_and(|v| v > 0.)
            || row.precipitation_probability.is_some_and(|v| v >= 40.);
        if !wet && row.precipitation.is_none() && row.precipitation_probability.is_none() {
            continue;
        }
        add(t.max(current), temp, wind, wet, row.condition, false);
    }
    slots.sort_by_key(|s| (std::cmp::Reverse(s.score), s.at));
    ensure!(!slots.is_empty(), "no usable walk forecast");
    Ok(Walk {
        windows: slots,
        observed_at: observed_at.filter(|_| live),
        live,
        unit,
        wind_unit,
        aqi,
    })
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, Debug)]
pub struct Energy {
    pub at: i64,
    pub kwh: f64,
    pub typical: Option<f64>,
    pub score: Option<i32>,
    pub matches: usize,
    pub temperature: Option<f64>,
    pub temp_unit: String,
    pub presence_matched: bool,
    pub rack_watts: Option<f64>,
    pub rack_typical: Option<f64>,
}
#[derive(Deserialize, Clone)]
struct Point {
    start: i64,
    mean: Option<f64>,
    change: Option<f64>,
}
struct Window {
    at: i64,
    energy: f64,
    temp: Option<f64>,
    presence: Option<bool>,
    rack: Option<f64>,
}
fn median(mut items: Vec<f64>) -> Option<f64> {
    if items.is_empty() {
        return None;
    }
    items.sort_by(f64::total_cmp);
    Some((items[(items.len() - 1) / 2] + items[items.len() / 2]) / 2.)
}
fn estimate(hour: Window, others: &[Window], unit: &str, matched: bool) -> Energy {
    let typical = (others.len() >= 3)
        .then(|| median(others.iter().map(|w| w.energy).collect()))
        .flatten()
        .filter(|x| *x > 0.001);
    let rack: Vec<_> = others.iter().filter_map(|w| w.rack).collect();
    let rack_typical = (rack.len() >= 3).then(|| median(rack)).flatten();
    Energy {
        at: hour.at,
        kwh: hour.energy,
        typical,
        score: typical
            .map(|base| (200. - 100. * hour.energy / base).round().clamp(0., 200.) as i32),
        matches: others.len(),
        temperature: hour.temp,
        temp_unit: unit.to_owned(),
        presence_matched: matched,
        rack_watts: hour.rack,
        rack_typical,
    }
}
fn occupancy(changes: &[Change], id: &str, start: i64) -> Option<bool> {
    let state = changes
        .iter()
        .filter(|c| c.source == id && c.at <= start)
        .max_by_key(|c| c.at)?;
    if changes
        .iter()
        .any(|c| c.source == id && c.at > start && c.at < start + 3600 && c.value != state.value)
    {
        return None;
    }
    match state.value.as_str() {
        "home" => Some(true),
        "away" => Some(false),
        _ => None,
    }
}
pub async fn energy(
    s: &mut Socket,
    st: &States,
    o: &Options,
    changes: &[Change],
    tz: Tz,
) -> Result<Energy> {
    let finish = now() / 3600 * 3600;
    let ids: Vec<_> = [&o.import_meter, &o.temperature, &o.rack_power]
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect();
    let unit = st
        .get(&o.import_meter)
        .and_then(|x| x.attributes.unit_of_measurement.as_deref())
        .context("meter units")?;
    let temp_unit = st
        .get(&o.temperature)
        .and_then(|x| x.attributes.unit_of_measurement.as_deref())
        .unwrap_or_default();
    let divisor = match unit {
        "kWh" => 1.,
        "Wh" => 1000.,
        _ => anyhow::bail!("expected energy"),
    };
    let data: HashMap<String, Vec<Point>> = s
        .request(
            "recorder/statistics_during_period",
            json!({
        "start_time":stamp(finish-28*86400)?,"end_time":stamp(finish)?,"statistic_ids":ids,
        "period":"hour","types":["change","mean","state"]}),
        )
        .await?;
    let get = |id: &str, t: i64| data.get(id)?.iter().find(|x| x.start == t * 1000);
    let project = |t: i64| {
        Some(Window {
            at: t,
            energy: get(&o.import_meter, t)?.change.filter(|x| *x >= 0.)? / divisor,
            temp: get(&o.temperature, t).and_then(|x| x.mean),
            presence: occupancy(changes, &o.presence, t),
            rack: get(&o.rack_power, t).and_then(|x| x.mean),
        })
    };
    let latest = [finish - 3600, finish - 7200]
        .into_iter()
        .find_map(project)
        .context("no recent interval")?;
    let hour = |t| DateTime::<Utc>::from_timestamp(t, 0).map(|x| x.with_timezone(&tz).hour());
    let mut candidates = vec![];
    for row in data.get(&o.import_meter).context("missing meter")? {
        let t = row.start / 1000;
        if t > latest.at - 22 * 3600 || hour(t) != hour(latest.at) {
            continue;
        }
        let Some(w) = project(t) else { continue };
        if !o.temperature.is_empty() {
            let (Some(v), Some(u)) = (
                w.temp.and_then(|x| fahrenheit(x, temp_unit)),
                latest.temp.and_then(|x| fahrenheit(x, temp_unit)),
            ) else {
                continue;
            };
            if (v - u).abs() > 8. {
                continue;
            }
        }
        if !o.presence.is_empty() && (latest.presence.is_none() || latest.presence != w.presence) {
            continue;
        }
        candidates.push(w)
    }
    Ok(estimate(
        latest,
        &candidates,
        temp_unit,
        !o.presence.is_empty(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_observations_leave_the_forecast_intact() {
        let slot = |station| Slot {
            at: 300,
            station,
            temperature: 65.,
            wind: 5.,
            rain: false,
            daylight: true,
            condition: "sunny".into(),
            score: 99,
        };
        let mut walk = Walk {
            windows: vec![slot(true), slot(false)],
            aqi: Some(19),
            live: true,
            observed_at: Some(100),
            unit: "°F".into(),
            wind_unit: "mph".into(),
        };
        walk.expire_station(399);
        assert!(walk.live);
        assert_eq!(walk.windows.len(), 2);
        walk.expire_station(400);
        assert!(!walk.live && walk.observed_at.is_none());
        assert_eq!(walk.windows.len(), 1);
        assert!(!walk.windows[0].station);
        assert_eq!(walk.aqi, Some(19));
        assert!(!fresh(Some(350), 349));
    }
    #[test]
    fn ranking() {
        assert!(rank(65., 4., false, true, "sunny") > rank(65., 4., true, true, "rainy"));
        assert!(rank(65., 4., false, true, "sunny") > rank(65., 4., false, false, "clear-night"));
        assert!(rank(64., 4., false, true, "sunny") > rank(88., 4., false, true, "sunny"));
    }
    #[test]
    fn calibration() {
        let point = |energy| Window {
            at: 10,
            energy,
            temp: None,
            presence: None,
            rack: None,
        };
        assert!(estimate(point(1.), &[point(1.)], "", false).score.is_none());
        let r = estimate(point(0.8), &[point(0.9), point(1.), point(1.8)], "", false);
        assert_eq!(r.score, Some(120));
        assert_eq!(median(vec![1., 2., 3., 4.]), Some(2.5));
    }
}
