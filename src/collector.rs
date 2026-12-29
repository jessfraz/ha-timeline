use crate::{
    ha::{self, Home, Registry, Socket, State, States, parse_time},
    insights,
    media::Media,
    model::{Camera, Change, FeedState, Options, Overview, Source, now, trim_text},
    protect, records,
    store::Store,
};
use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::RwLock, time::sleep};

pub struct Timeline {
    pub db: Store,
    pub home: Home,
    pub options: Options,
    pub media: Media,
    dashboard: RwLock<Overview>,
    active: RwLock<HashMap<String, i64>>,
}
#[derive(Deserialize)]
struct Zone {
    time_zone: String,
}

impl Timeline {
    pub fn new(db: Store, home: Home, options: Options, media: Media) -> Self {
        Self {
            db,
            home,
            dashboard: RwLock::new(Overview {
                timezone: "UTC".to_owned(),
                history_days: options.history_days,
                camera_days: options.days,
                presence: options.presence.clone(),
                classify: options.classify,
                packages: options.packages,
                maintenance: options.maintenance,
                ..Default::default()
            }),
            options,
            media,
            active: RwLock::new(HashMap::new()),
        }
    }
    pub async fn allowed(&self, source: &Source) -> bool {
        self.selected(source).await
            && (source.kind != "animal" || !self.options.classify || source.status == "ready")
    }
    async fn selected(&self, source: &Source) -> bool {
        self.dashboard.read().await.cameras.iter().any(|c| {
            c.entity == source.camera
                && c.nvr == source.nvr
                && if source.kind == "animal" {
                    c.wildlife
                } else {
                    c.delivery || c.replay
                }
        })
    }
    pub async fn delivery_cameras(&self) -> (String, Vec<Camera>) {
        let d = self.dashboard.read().await;
        (
            d.timezone.clone(),
            d.cameras.iter().filter(|c| c.delivery).cloned().collect(),
        )
    }
    pub async fn camera(&self, entity: &str) -> Option<Camera> {
        self.dashboard
            .read()
            .await
            .cameras
            .iter()
            .find(|c| c.wildlife && c.entity == entity)
            .cloned()
    }
    pub async fn overview(&self) -> Result<Overview> {
        let mut data = self.dashboard.read().await.clone();
        data.now = now();
        if let Some(walk) = &mut data.walk {
            walk.expire_station(data.now);
        }
        let active = self.active.read().await;
        let mut messages: Vec<_> = active
            .iter()
            .filter(|(_, t)| (0..=90).contains(&(data.now - **t)))
            .collect();
        messages.sort_unstable_by_key(|(_, t)| std::cmp::Reverse(**t));
        data.realtime = messages.into_iter().map(|(id, _)| id.clone()).collect();
        drop(active);
        let start = data.now - 86400 * i64::from(self.options.history_days);
        let tracked: HashSet<_> = self.options.tracked().into_iter().collect();
        data.changes = self.db.changes(start).await?;
        data.changes.retain(|r| tracked.contains(&r.source));
        if data.changes.len() == 30000 {
            data.status
                .history
                .failed("Showing the latest 30,000 changes")
        }
        for id in tracked {
            if let Some(mut row) = self.db.latest_before(&id, start).await? {
                row.seed = true;
                data.changes.push(row);
            }
        }
        if self.options.packages {
            data.deliveries = self.db.deliveries(start).await?
        }
        if self.options.maintenance {
            data.tasks = self.db.tasks(start).await?
        }
        let visible: HashMap<_, _> = data.cameras.iter().map(|c| (&c.entity, c)).collect();
        let mut clips = self.db.list(data.now - 366 * 86400).await?;
        clips.retain(|clip| {
            visible.get(&clip.camera).is_some_and(|c| {
                if clip.kind == "animal" {
                    c.wildlife
                } else if clip.favorite {
                    c.delivery || c.replay
                } else {
                    clip.at >= start
                        && ((c.delivery
                            && data.deliveries.iter().any(|d| {
                                clip.at <= d.at + 600 && clip.at + clip.duration >= d.at - 600
                            }))
                            || (c.replay
                                && !c.area.is_empty()
                                && data.changes.iter().any(|e| {
                                    e.area == c.area
                                        && (e.source.starts_with("cover.")
                                            || e.source.starts_with("event."))
                                        && clip.at <= e.at + 300
                                        && clip.at + clip.duration >= e.at - 15
                                })))
                }
            })
        });
        if data.classify {
            data.status.pending = clips.iter().filter(|c| c.status == "pending").count();
        }
        data.clips = clips;
        Ok(data)
    }
    pub async fn refresh(&self, archive: bool) -> Result<()> {
        let end = now();
        let o = &self.options;
        let start = end - i64::from(o.history_days) * 86400;
        let zone: Zone = self.home.read("config").await.context("config")?;
        let tz = zone.time_zone.parse::<Tz>()?;
        self.dashboard.write().await.timezone = zone.time_zone;
        let mut s = self.home.socket().await.context("connect")?;
        let registry = Registry::load(&mut s).await.context("registry")?;
        let mut wanted = o.tracked();
        wanted.extend([
            o.temperature.clone(),
            o.wind.clone(),
            o.precipitation.clone(),
            o.air_quality.clone(),
            o.observation.clone(),
            o.import_meter.clone(),
            o.rack_power.clone(),
            "sun.sun".to_owned(),
        ]);
        let states = ha::states(&self.home, &wanted).await.context("states")?;
        let cursor = self
            .db
            .cursor("history")
            .await?
            .map_or(start, |n| (n - 180).max(start));
        let h = self.history(&mut s, &registry, &states, cursor, end).await;
        if h.is_ok() {
            self.db.mark("history", end).await?
        }
        report(
            &mut self.dashboard.write().await.status.history,
            h,
            "Some household history is missing",
        );
        if o.packages {
            let result = records::deliveries(&self.home, &self.db, o, start, end).await;
            report(
                &mut self.dashboard.write().await.status.packages,
                result,
                "Carrier records could not be checked",
            );
        }
        if o.maintenance {
            let result = records::tasks(&self.home, &self.db, start, end).await;
            report(
                &mut self.dashboard.write().await.status.maintenance,
                result,
                "Task history could not be checked",
            );
        }
        if !o.weather.is_empty() {
            let result = insights::walk(&mut s, &states, o).await;
            let mut d = self.dashboard.write().await;
            match result {
                Ok(w) => {
                    d.walk = Some(w);
                    d.status.forecasts.success()
                }
                Err(_) => {
                    d.walk = None;
                    d.status.forecasts.failed("Forecast unavailable")
                }
            }
        }
        if archive && !o.import_meter.is_empty() {
            let changes = self.db.changes(start).await?;
            let energy = insights::energy(&mut s, &states, o, &changes, tz).await;
            let mut d = self.dashboard.write().await;
            match energy {
                Ok(v) => {
                    d.energy = Some(v);
                    d.status.energy.success()
                }
                Err(_) => {
                    d.energy = None;
                    d.status.energy.failed("No complete energy comparison")
                }
            }
        }
        if archive {
            self.media.clean(&self.db.prune(start).await?).await?;
            let cams = protect::discover(&mut s, &registry, o)
                .await
                .context("discover cameras")?;
            let complete = cams.len() == o.cameras().len();
            self.dashboard.write().await.cameras = cams.clone();
            let since = end - 86400 * i64::from(o.days);
            let r = protect::archive(&mut s, &self.db, &cams, tz, since, end)
                .await
                .and_then(|_| {
                    ensure!(complete, "camera not registered");
                    Ok(())
                });
            report(
                &mut self.dashboard.write().await.status.cameras,
                r,
                "Camera history is partial",
            );
        }
        Ok(())
    }
    async fn history(
        &self,
        s: &mut Socket,
        registry: &Registry,
        states: &States,
        start: i64,
        end: i64,
    ) -> Result<()> {
        let ids = self.options.tracked();
        let series = s.history(&ids, start, end, true).await?;
        let mut rows = vec![];
        for id in &ids {
            let name = states
                .get(id)
                .map(State::title)
                .unwrap_or_else(|| id.clone());
            for row in series.get(id).into_iter().flatten() {
                let Some(t) = row.time() else { continue };
                let event = id.starts_with("event.");
                let at = if event {
                    let Some(parsed) = parse_time(&row.s).filter(|ts| *ts >= start && *ts <= end)
                    else {
                        continue;
                    };
                    parsed
                } else {
                    t.max(start)
                };
                if let Some(value) = project(
                    id,
                    &row.s,
                    row.a.event_type.as_deref(),
                    states
                        .get(id)
                        .and_then(|state| state.attributes.device_class.as_deref()),
                ) {
                    rows.push(Change {
                        source: id.clone(),
                        name: name.clone(),
                        area: registry.area(id),
                        at,
                        value,
                        seed: !event && t <= start,
                    });
                }
            }
        }
        self.db.observe(&rows).await?;
        ensure!(
            ids.iter().all(|k| states.contains_key(k)),
            "some sources were not registered"
        );
        Ok(())
    }
    async fn listen(&self) -> Result<()> {
        let mut s = self.home.socket().await?;
        protect::subscribe(&mut s).await?;
        let ids: HashSet<_> = self.options.tracked().into_iter().collect();
        let mut signals = HashMap::new();
        let mut updated = 0;
        self.dashboard.write().await.status.live.success();
        loop {
            let mut value = s.recv().await?;
            if now() - updated >= 20 {
                let mut d = self.dashboard.write().await;
                signals = protect::by_signal(&d.cameras);
                d.status.live.success();
                updated = now();
            }
            let Some(data) = value.pointer_mut("/event/data/new_state") else {
                continue;
            };
            let Some(id) = data.get("entity_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let watch = ids.contains(id);
            let camera = signals.get(id).cloned();
            if !watch && camera.is_none() {
                continue;
            }
            let Ok(state) = serde_json::from_value::<State>(data.take()) else {
                continue;
            };
            if let Some(cam) = camera
                && let Some(clip) = protect::live(&cam, &state)
            {
                if clip.kind == "animal" {
                    self.active
                        .write()
                        .await
                        .insert(cam.entity.clone(), clip.at);
                }
                self.db.index(&[clip]).await?;
            }
            if watch {
                let mut d = self.dashboard.write().await;
                d.status.history.updated = Some(now());
                drop(d);
                let Some(text) = project(
                    &state.entity_id,
                    &state.state,
                    state.attributes.event_type.as_deref(),
                    state.attributes.device_class.as_deref(),
                ) else {
                    continue;
                };
                let event = state.entity_id.starts_with("event.");
                let at = if event {
                    parse_time(&state.state)
                } else {
                    parse_time(&state.last_updated)
                };
                let Some(at) = at else { continue };
                if !event
                    && value
                        .pointer("/event/data/old_state/state")
                        .and_then(|v| v.as_str())
                        == Some(&state.state)
                {
                    continue;
                }
                let old = self.db.latest_before(&state.entity_id, at + 1).await?;
                if !event && old.as_ref().is_some_and(|r| r.value == text) {
                    continue;
                }
                self.db
                    .observe(&[Change {
                        area: old.map(|x| x.area).unwrap_or_default(),
                        name: state.title(),
                        source: state.entity_id,
                        at,
                        value: text,
                        seed: false,
                    }])
                    .await?;
            }
        }
    }
    pub async fn classify_one(&self) -> Result<bool> {
        let pending = self.db.pending().await?;
        for source in pending {
            if !self.selected(&source).await {
                continue;
            }
            let result = self
                .media
                .analyze(&self.home, &self.db, &source, &self.options)
                .await;
            if result.is_err() {
                self.db.retry(&source.id).await?
            }
            report(
                &mut self.dashboard.write().await.status.labels,
                result,
                "Some clips are unavailable for analysis",
            );
            return Ok(true);
        }
        Ok(false)
    }
    pub fn start(self: &Arc<Self>) -> Vec<tokio::task::JoinHandle<()>> {
        let first = self.clone();
        let stream = self.clone();
        let mut handles = vec![
            tokio::spawn(async move {
                let mut last = 0;
                loop {
                    let archive = now() - last > 600;
                    if first.refresh(archive).await.is_ok() {
                        if archive {
                            last = now()
                        }
                        sleep(Duration::from_secs(150)).await;
                    } else {
                        let mut d = first.dashboard.write().await;
                        d.status.history.failed("Reconnecting to Home Assistant");
                        d.walk = None;
                        drop(d);
                        sleep(Duration::from_secs(30)).await;
                    }
                }
            }),
            tokio::spawn(async move {
                loop {
                    let _ = stream.listen().await;
                    stream
                        .dashboard
                        .write()
                        .await
                        .status
                        .live
                        .failed("Reconnecting to live events");
                    sleep(Duration::from_secs(10)).await;
                }
            }),
        ];
        if self.options.classify {
            let worker = self.clone();
            handles.push(tokio::spawn(async move {
                while worker.media.prepare().await.is_err() {
                    worker
                        .dashboard
                        .write()
                        .await
                        .status
                        .labels
                        .failed("Waiting for verified SpeciesNet weights");
                    sleep(Duration::from_secs(120)).await;
                }
                worker.dashboard.write().await.status.labels.success();
                loop {
                    let seconds = match worker.classify_one().await {
                        Ok(true) => 1,
                        Ok(false) => 10,
                        Err(_) => 60,
                    };
                    sleep(Duration::from_secs(seconds)).await;
                }
            }));
        }
        handles
    }
}

fn project(id: &str, value: &str, event: Option<&str>, class: Option<&str>) -> Option<String> {
    if id.starts_with("event.") {
        return event.map(|s| trim_text(s, 64)).filter(|v| !v.is_empty());
    }
    if matches!(value, "unknown" | "unavailable") {
        return Some(value.to_owned());
    }
    if id.starts_with("person.") {
        return Some(if value == "home" { "home" } else { "away" }.into());
    }
    if id.starts_with("binary_sensor.") && matches!(value, "on" | "off") {
        let terms = match class {
            Some("door" | "garage_door" | "opening" | "window") => Some(("open", "closed")),
            Some("lock") => Some(("unlocked", "locked")),
            Some("plug" | "connectivity") => Some(("connected", "disconnected")),
            Some("battery_charging") => Some(("charging", "not charging")),
            Some("motion") => Some(("motion", "no motion")),
            Some("occupancy" | "presence") => Some(("occupied", "clear")),
            Some("moisture") => Some(("wet", "dry")),
            Some("problem") => Some(("problem", "clear")),
            _ => None,
        };
        if let Some((on, off)) = terms {
            return Some(if value == "on" { on } else { off }.into());
        }
    }
    Some(trim_text(value, 48))
}
fn report(feed: &mut FeedState, result: Result<()>, msg: &str) {
    match result {
        Ok(()) => feed.success(),
        Err(_) => {
            feed.failed(msg);
            eprintln!("{msg}");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_state_uses_ha_semantics() {
        for (value, kind, expected) in [
            ("on", "door", "open"),
            ("on", "lock", "unlocked"),
            ("off", "plug", "disconnected"),
            ("off", "battery_charging", "not charging"),
            ("unavailable", "window", "unavailable"),
            ("off", "other", "off"),
        ] {
            assert_eq!(
                project("binary_sensor.example", value, None, Some(kind)).as_deref(),
                Some(expected)
            );
        }
    }
    #[test]
    fn private_presence() {
        assert_eq!(
            project("person.homeowner", "work", None, None).as_deref(),
            Some("away")
        );
        assert_eq!(
            project("person.homeowner", "unavailable", None, None).as_deref(),
            Some("unavailable")
        );
        assert_eq!(project("event.sensor", "2021-04-03", None, None), None);
    }
}
