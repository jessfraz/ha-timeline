//! UniFi Protect via Home Assistant, never direct camera credentials.
//! Live events carry event_id. Recorder often drops it, so reconcile against
//! HA's Object Detections media directories after restarts.
use crate::{
    ha::{Media, Registry, Socket, State, parse_time},
    model::{Camera, Detection, Options, now, trim_text, valid_id},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};

pub async fn discover(s: &mut Socket, reg: &Registry, o: &Options) -> Result<Vec<Camera>> {
    if o.cameras().is_empty() {
        return Ok(vec![]);
    }
    let roots = s.browse("media-source://unifiprotect").await?;
    let mut dirs = vec![];
    for item in roots {
        if item.media_content_id.contains(":browse:") {
            dirs.push(item)
        } else if !item.can_play {
            dirs.extend(s.browse(&item.media_content_id).await?)
        }
    }
    let mut cameras = vec![];
    for id in o.cameras() {
        let Some(e) = reg
            .entities
            .get(id)
            .filter(|x| x.platform == "unifiprotect")
        else {
            continue;
        };
        let Some(device) = e.device_id.as_deref().and_then(|d| reg.devices.get(d)) else {
            continue;
        };
        let Some(nvr) = e.config_entry_id.as_deref().filter(|v| valid_id(v)) else {
            continue;
        };
        let Some(key) = device
            .configuration_url
            .as_deref()
            .and_then(|x| x.trim_end_matches('/').rsplit('/').next())
            .filter(|v| valid_id(v))
        else {
            continue;
        };
        let Some(folder) = dirs
            .iter()
            .find(|r| r.media_content_id.ends_with(&format!(":browse:{key}")))
        else {
            continue;
        };
        let signal = |domain: &str, k: &str| {
            reg.entities
                .values()
                .find(|d| {
                    d.device_id == e.device_id
                        && d.entity_id.starts_with(domain)
                        && d.translation_key.as_deref() == Some(k)
                })
                .map(|d| d.entity_id.clone())
                .unwrap_or_default()
        };
        let name = device
            .name_by_user
            .as_deref()
            .or(device.name.as_deref())
            .unwrap_or(id);
        cameras.push(Camera {
            entity: id.to_string(),
            area: reg.area(id),
            name: trim_text(name, 96),
            wildlife: o.wildlife_cameras.contains(&id.to_string()),
            delivery: o.delivery_cameras.contains(&id.to_string()),
            replay: o.replay_cameras.contains(&id.to_string()),
            device: key.to_owned(),
            nvr: nvr.to_owned(),
            folder: folder.media_content_id.clone(),
            signal: signal("event.", "smart_detection"),
            animal_sensor: signal("binary_sensor.", "animal_detected"),
        });
    }
    Ok(cameras)
}
fn kind(camera: &Camera, labels: &str) -> Option<String> {
    let labels = labels.to_ascii_lowercase();
    let has = |label: &str| {
        labels
            .split(|x: char| !x.is_ascii_alphabetic())
            .any(|x| x == label)
    };
    let person = has("person") || has("face") || has("human");
    let parcel = has("package") || has("parcel");
    let animal = has("animal") || has("pet");
    let vehicle = [
        "vehicle",
        "plate",
        "car",
        "truck",
        "bus",
        "licenseplate",
        "motorcycle",
    ]
    .iter()
    .any(|x| has(x));
    if camera.wildlife && animal && !person && !vehicle && !parcel {
        return Some("animal".into());
    }
    if !(camera.delivery || camera.replay) {
        return None;
    }
    if parcel {
        Some("package".into())
    } else if person {
        Some("person".into())
    } else if vehicle {
        Some("vehicle".into())
    } else {
        None
    }
}
pub fn live(camera: &Camera, state: &State) -> Option<Detection> {
    let event = state
        .attributes
        .event_id
        .as_deref()
        .filter(|x| valid_id(x))?;
    let names = state
        .attributes
        .smart_detect_types
        .as_deref()
        .unwrap_or(&[])
        .join(",");
    let kind = kind(
        camera,
        &format!(
            "{},{}",
            state.attributes.event_type.as_deref().unwrap_or_default(),
            names
        ),
    )?;
    let at = parse_time(&state.state).or_else(|| parse_time(&state.last_updated))?;
    Some(Detection {
        camera: camera.entity.clone(),
        nvr: camera.nvr.clone(),
        event: event.into(),
        at,
        kind,
        duration: 0,
    })
}
fn duration(v: &str) -> i64 {
    v.split_whitespace()
        .filter_map(|t| {
            let scale = if t.ends_with('s') {
                1
            } else if t.ends_with('m') {
                60
            } else {
                return None;
            };
            t.get(..t.len() - 1)?
                .parse::<i64>()
                .ok()
                .filter(|n| (0..=3600).contains(n))
                .map(|n| n * scale)
        })
        .sum::<i64>()
        .clamp(1, 3600)
}
fn parse(camera: &Camera, item: &Media, tz: Tz) -> Option<Detection> {
    let (_, event) = item.media_content_id.rsplit_once(":event:")?;
    if !item.can_play || !valid_id(event) {
        return None;
    }
    let (prefix, labels) = item.title.rsplit_once(" - ")?;
    let kind = kind(camera, labels)?;
    let mut words = prefix.split_whitespace();
    let (day, clock) = (words.next()?, words.next()?);
    let t = NaiveDateTime::parse_from_str(&format!("{day} {clock}"), "%m/%d/%y %H:%M:%S").ok()?;
    // A local fall-back hour isn't enough evidence to select either instant.
    let at = tz.from_local_datetime(&t).single()?.timestamp();
    Some(Detection {
        camera: camera.entity.clone(),
        nvr: camera.nvr.clone(),
        event: event.into(),
        at,
        duration: duration(prefix),
        kind,
    })
}

pub async fn archive(
    s: &mut Socket,
    db: &Store,
    cameras: &[Camera],
    tz: Tz,
    from: i64,
    until: i64,
) -> Result<()> {
    if cameras.is_empty() {
        return Ok(());
    }
    let local_date =
        |t| DateTime::from_timestamp(t, 0).map(|dt| dt.with_timezone(&tz).date_naive());
    let today = local_date(until).context("invalid timestamp")?;
    let earliest = local_date(from).context("invalid timestamp")?;
    let ids: Vec<_> = cameras
        .iter()
        .filter(|c| c.wildlife && !c.animal_sensor.is_empty())
        .map(|c| c.animal_sensor.clone())
        .collect();
    let animals = s
        .history(&ids, from, until, false)
        .await
        .unwrap_or_default();
    let changes = db.changes(from).await?;
    let delivery = db.deliveries(from).await?;
    let mut errors = 0;
    for cam in cameras {
        let mut days = BTreeSet::new();
        let mut add = |t: i64| {
            for tt in [t - 600, t, t + 600] {
                if let Some(d) = local_date(tt)
                    && d >= earliest
                    && d <= today
                {
                    days.insert(d);
                }
            }
        };
        if cam.wildlife {
            if let Some(rows) = animals.get(&cam.animal_sensor) {
                for row in rows.iter().filter(|x| x.s == "on") {
                    if let Some(t) = row.time() {
                        add(t)
                    }
                }
            } else {
                for n in 0..=((until - from) / 86400) {
                    add(until - n * 86400)
                }
            }
        }
        if cam.replay {
            for change in changes.iter().filter(|r| {
                !r.seed
                    && !r.area.is_empty()
                    && r.area == cam.area
                    && (r.source.starts_with("cover.") || r.source.starts_with("event."))
            }) {
                add(change.at)
            }
        }
        if cam.delivery {
            for p in &delivery {
                add(p.at)
            }
        }
        add(until);
        for date in days.into_iter().rev() {
            let key = format!("archive:{}:{date}", cam.entity);
            let last = db.cursor(&key).await?.unwrap_or_default();
            if last > 0 && ((date < today && local_date(last) > Some(date)) || now() - last < 300) {
                continue;
            }
            let page = day(s, cam, date, tz).await;
            match page {
                Ok(clips) => {
                    db.index(&clips).await?;
                    db.mark(&key, now()).await?;
                }
                Err(_) => errors += 1,
            }
        }
    }
    ensure!(errors == 0, "some camera history could not be read");
    Ok(())
}
async fn day(s: &mut Socket, cam: &Camera, date: NaiveDate, tz: Tz) -> Result<Vec<Detection>> {
    let folder = format!(
        "{}:smart:range:{}:{}:{}",
        cam.folder,
        date.year(),
        date.month(),
        date.day()
    );
    let rows = s.browse(&folder).await?;
    let mut clips = vec![];
    for row in &rows {
        if let Some(c) = parse(cam, row, tz) {
            clips.push(c)
        }
    }
    Ok(clips)
}

pub fn by_signal(cameras: &[Camera]) -> HashMap<String, Camera> {
    cameras
        .iter()
        .filter(|c| !c.signal.is_empty())
        .map(|c| (c.signal.clone(), c.clone()))
        .collect()
}
pub async fn subscribe(s: &mut Socket) -> Result<()> {
    s.request::<serde_json::Value>("subscribe_events", json!({"event_type":"state_changed"}))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn media(title: &str) -> Media {
        Media {
            title: title.into(),
            can_play: true,
            media_content_id: "media-source://unifiprotect/demo:event:demo-001".into(),
        }
    }
    #[test]
    fn separate_people() {
        let c = Camera {
            wildlife: true,
            delivery: true,
            ..Default::default()
        };
        let a = parse(
            &c,
            &media("05/13/26 22:45:08 1m 12s Object Detection - Animal"),
            chrono_tz::UTC,
        )
        .unwrap();
        assert_eq!(a.duration, 72);
        assert_eq!(a.kind, "animal");
        assert_eq!(kind(&c, "ANIMAL, FACE").as_deref(), Some("person"));
        assert_eq!(kind(&c, "person, PACKAGE").as_deref(), Some("package"));
        assert!(
            parse(
                &c,
                &media("11/01/26 01:45:08 10s Object Detection - Animal"),
                chrono_tz::America::Chicago
            )
            .is_none()
        );
    }
}
