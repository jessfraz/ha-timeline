//! Small client for a fixed set of Home Assistant reads. Never proxy a URL
//! supplied by the frontend or hand the Supervisor token to a browser or worker.
use crate::model::{entity_id, trim_text, valid_id};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Response, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

#[derive(Clone)]
pub struct Home {
    api: String,
    ws: String,
    token: String,
    client: Client,
}
impl Home {
    pub fn supervisor() -> Result<Self> {
        Self::new(
            "http://supervisor/core/api/".to_owned(),
            "ws://supervisor/core/websocket".to_owned(),
            std::env::var("SUPERVISOR_TOKEN")?,
        )
    }
    pub fn local() -> Result<Self> {
        let base = url::Url::parse(&std::env::var("HOME_ASSISTANT_URL")?)?;
        ensure!(
            base.scheme() == "https"
                && base.username().is_empty()
                && base.password().is_none()
                && base.path() == "/"
                && base.query().is_none()
                && base.fragment().is_none(),
            "Use an HTTPS origin"
        );
        let origin = base.origin().ascii_serialization();
        Self::new(
            format!("{origin}/api/"),
            format!("{}/api/websocket", origin.replacen("https:", "wss:", 1)),
            std::env::var("HOME_ASSISTANT_TOKEN")?,
        )
    }
    fn new(api: String, ws: String, token: String) -> Result<Self> {
        ensure!(!token.is_empty(), "API access not configured");
        Ok(Self {
            api,
            ws,
            token,
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(12))
                .timeout(Duration::from_secs(95))
                .build()?,
        })
    }
    pub async fn get(&self, path: &str) -> Result<Response> {
        ensure!(
            !path.contains("..") && !path.starts_with('/') && !path.contains(':'),
            "Invalid resource path"
        );
        let r = self
            .client
            .get(format!("{}{path}", self.api))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("Home Assistant connection"))?;
        ensure!(
            r.status().is_success(),
            "Home Assistant HTTP {}",
            r.status().as_u16()
        );
        Ok(r)
    }
    pub async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.get(path)
            .await?
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("unexpected API result"))
    }
    pub async fn socket(&self) -> Result<Socket> {
        let (ws, _) = timeout(Duration::from_secs(15), connect_async(&self.ws)).await??;
        let mut s = Socket { ws, seq: 0 };
        ensure!(
            s.recv().await?["type"] == "auth_required",
            "authentication required"
        );
        s.send(json!({"type":"auth","access_token":self.token}))
            .await?;
        ensure!(
            s.recv().await?["type"] == "auth_ok",
            "Home Assistant authentication failed"
        );
        Ok(s)
    }
    pub async fn notify(&self, service: &str, title: &str, body: &str, tag: &str) -> Result<()> {
        ensure!(
            service.starts_with("notify.mobile_app_") && entity_id(service),
            "Invalid phone"
        );
        let path = format!("{}services/notify/{}", self.api, &service[7..]);
        let mut data =
            json!({"tag":tag,"group":"timeline","push":{"interruption-level":"passive"}});
        if let Ok(mut socket) = self.socket().await
            && let Ok(panels) = socket
                .request::<HashMap<String, Panel>>("get_panels", json!({}))
                .await
            && let Some(url) = panel_url(panels)
        {
            data["url"] = url.into();
        }
        let res = self
            .client
            .post(path)
            .bearer_auth(&self.token)
            .json(&json!({
                "title":title,"message":body,"data":data
            }))
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("phone request failed"))?;
        ensure!(res.status().is_success(), "phone request not accepted");
        Ok(())
    }
}
#[derive(Deserialize)]
struct Panel {
    component_name: String,
    url_path: String,
}
fn panel_url(panels: HashMap<String, Panel>) -> Option<String> {
    let mut matches = panels.into_iter().filter(|(key, panel)| {
        panel.component_name == "app"
            && key == &panel.url_path
            && valid_id(key)
            && key.ends_with("_timeline")
    });
    let path = matches.next()?.0;
    matches.next().is_none().then(|| format!("/{path}"))
}
pub struct Socket {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    seq: u64,
}
impl Socket {
    async fn send(&mut self, v: Value) -> Result<()> {
        timeout(
            Duration::from_secs(10),
            self.ws.send(Message::text(v.to_string())),
        )
        .await??;
        Ok(())
    }
    pub async fn recv(&mut self) -> Result<Value> {
        loop {
            let msg = timeout(Duration::from_secs(90), self.ws.next())
                .await?
                .context("WebSocket closed")??;
            match msg {
                Message::Text(t) => return Ok(serde_json::from_str(&t)?),
                Message::Ping(p) => self.ws.send(Message::Pong(p)).await?,
                Message::Close(_) => bail!("Home Assistant closed the connection"),
                _ => {}
            }
        }
    }
    pub async fn request<T: DeserializeOwned>(&mut self, kind: &str, mut body: Value) -> Result<T> {
        self.seq += 1;
        body["id"] = self.seq.into();
        body["type"] = kind.into();
        self.send(body).await?;
        loop {
            let mut v = self.recv().await?;
            if v["id"] != self.seq || v["type"] != "result" {
                continue;
            }
            ensure!(
                v["success"] == true,
                "{} rejected ({})",
                kind,
                v["error"]["code"].as_str().unwrap_or("unknown")
            );
            return serde_json::from_value(v["result"].take())
                .with_context(|| format!("Invalid {kind} result"));
        }
    }
    pub async fn history(
        &mut self,
        ids: &[String],
        start: i64,
        end: i64,
        attrs: bool,
    ) -> Result<HashMap<String, Vec<Row>>> {
        if ids.is_empty() || end <= start {
            return Ok(HashMap::new());
        }
        self.request(
            "history/history_during_period",
            json!({"entity_ids":ids,
            "start_time":stamp(start)?,"end_time":stamp(end)?,"minimal_response":!attrs,
            "no_attributes":!attrs,"significant_changes_only":true}),
        )
        .await
    }
    pub async fn browse(&mut self, source: &str) -> Result<Vec<Media>> {
        ensure!(
            source.starts_with("media-source://unifiprotect"),
            "Wrong media provider"
        );
        let dir: Folder = self
            .request(
                "media_source/browse_media",
                json!({"media_content_id":source}),
            )
            .await?;
        Ok(dir.children)
    }
}
pub fn stamp(t: i64) -> Result<String> {
    Ok(DateTime::<Utc>::from_timestamp(t, 0)
        .context("invalid date")?
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}
pub fn parse_time(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.timestamp())
}
#[derive(Deserialize)]
struct Folder {
    children: Vec<Media>,
}
#[derive(Deserialize)]
pub struct Media {
    pub title: String,
    pub media_content_id: String,
    #[serde(default)]
    pub can_play: bool,
}
#[derive(Deserialize, Debug)]
pub struct Row {
    pub s: String,
    pub lc: Option<f64>,
    pub lu: Option<f64>,
    #[serde(default)]
    pub a: Attributes,
}
impl Row {
    pub fn time(&self) -> Option<i64> {
        self.lc
            .or(self.lu)
            .filter(|n| n.is_finite())
            .map(|n| n as i64)
    }
}
#[derive(Debug, Default, Deserialize)]
pub struct Attributes {
    pub friendly_name: Option<String>,
    pub device_class: Option<String>,
    pub event_type: Option<String>,
    pub event_id: Option<String>,
    pub smart_detect_types: Option<Vec<String>>,
    pub unit_of_measurement: Option<String>,
    pub temperature_unit: Option<String>,
    pub wind_speed_unit: Option<String>,
    pub precipitation_unit: Option<String>,
    pub next_rising: Option<String>,
    pub next_setting: Option<String>,
}
#[derive(Deserialize)]
pub struct State {
    pub entity_id: String,
    pub state: String,
    pub attributes: Attributes,
    pub last_updated: String,
}
impl State {
    pub fn title(&self) -> String {
        self.attributes
            .friendly_name
            .as_deref()
            .map(|s| trim_text(s, 110))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.entity_id.clone())
    }
    pub fn number(&self) -> Option<f64> {
        self.state.parse::<f64>().ok().filter(|x| x.is_finite())
    }
}
pub type States = HashMap<String, State>;
pub async fn states(home: &Home, wanted: &[String]) -> Result<States> {
    let ss: Vec<Value> = home.read("states").await?;
    let mut kept = HashMap::new();
    for s in ss {
        if s["entity_id"]
            .as_str()
            .is_some_and(|id| wanted.iter().any(|w| w == id))
        {
            let state: State = serde_json::from_value(s)?;
            kept.insert(state.entity_id.clone(), state);
        }
    }
    Ok(kept)
}
#[derive(Deserialize)]
pub struct Entity {
    pub entity_id: String,
    pub device_id: Option<String>,
    pub area_id: Option<String>,
    pub config_entry_id: Option<String>,
    pub platform: String,
    pub translation_key: Option<String>,
}
#[derive(Deserialize)]
pub struct Device {
    pub id: String,
    pub area_id: Option<String>,
    pub configuration_url: Option<String>,
    pub name_by_user: Option<String>,
    pub name: Option<String>,
}
#[derive(Default)]
pub struct Registry {
    pub entities: HashMap<String, Entity>,
    pub devices: HashMap<String, Device>,
}
impl Registry {
    pub async fn load(s: &mut Socket) -> Result<Self> {
        let es: Vec<Entity> = s.request("config/entity_registry/list", json!({})).await?;
        let ds: Vec<Device> = s.request("config/device_registry/list", json!({})).await?;
        Ok(Self {
            entities: es.into_iter().map(|x| (x.entity_id.clone(), x)).collect(),
            devices: ds.into_iter().map(|x| (x.id.clone(), x)).collect(),
        })
    }
    pub fn area(&self, id: &str) -> String {
        self.entities
            .get(id)
            .and_then(|e| {
                e.area_id
                    .as_ref()
                    .or_else(|| self.devices.get(e.device_id.as_ref()?)?.area_id.as_ref())
            })
            .filter(|s| valid_id(s))
            .cloned()
            .unwrap_or_default()
    }
}
