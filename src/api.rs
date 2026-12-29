//! Supervisor-only ingress. No public port or unauthenticated media URLs.
use crate::{
    collector::Timeline,
    media,
    model::{Clip, Overview, Source, entity_id, trim_text},
};
use anyhow::{Context, Result, anyhow};
use chrono::{NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use dropshot::{
    ApiDescription, Body, ClientErrorStatusCode as Status, ConfigDropshot, HttpError,
    HttpResponseUpdatedNoContent, HttpServer, HttpServerStarter, Path, RequestContext, TypedBody,
    endpoint,
};
use http::Response;
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

type Request = RequestContext<Arc<Timeline>>;
type Reply = std::result::Result<Response<Body>, HttpError>;
fn failure() -> HttpError {
    HttpError::for_internal_error("Timeline request failed".to_owned())
}
fn miss() -> HttpError {
    HttpError::for_not_found(None, "This recording is not available.".to_owned())
}
fn ingress(req: &Request) -> Result<(), HttpError> {
    if req.request.remote_addr().ip() != IpAddr::V4(Ipv4Addr::new(172, 30, 32, 2))
        || !req.request.headers().contains_key("x-remote-user-id")
    {
        return Err(HttpError::for_client_error(
            None,
            Status::FORBIDDEN,
            "Open Timeline in Home Assistant.".into(),
        ));
    }
    Ok(())
}
fn response(mime: &str) -> http::response::Builder {
    Response::builder().header("content-type",mime).header("cache-control","private, no-store")
    .header("referrer-policy","no-referrer")
    .header("content-security-policy","default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; object-src 'none'; frame-ancestors 'self'; base-uri 'self'; form-action 'self'")
    .header("x-content-type-options","nosniff")
}
fn reply(content: impl Into<Body>, mime: &str) -> Reply {
    response(mime).body(content.into()).map_err(|_| failure())
}
macro_rules! asset {
    ($name:ident,$route:literal,$mime:literal,$text:expr) => {
        #[endpoint{method=GET,path=$route,tags=["web"]}]
        async fn $name(r: RequestContext<Arc<Timeline>>) -> Result<Response<Body>, HttpError> {
            ingress(&r)?;
            reply($text, $mime)
        }
    };
}
asset!(
    index,
    "/",
    "text/html; charset=utf-8",
    ha_app_ui::web_asset!("index.html").replace("__VERSION__", env!("CARGO_PKG_VERSION"))
);
asset!(
    kit_script,
    "/app-kit.js",
    "text/javascript",
    ha_app_ui::SCRIPT
);
asset!(kit_style, "/app-kit.css", "text/css", ha_app_ui::STYLESHEET);
asset!(
    app_script,
    "/app.js",
    "text/javascript",
    ha_app_ui::web_asset!("app.js")
);
asset!(
    domain_script,
    "/timeline.js",
    "text/javascript",
    ha_app_ui::web_asset!("timeline.js")
);
asset!(
    style,
    "/style.css",
    "text/css",
    ha_app_ui::web_asset!("style.css")
);
asset!(
    mark,
    "/mark.svg",
    "image/svg+xml",
    ha_app_ui::web_asset!("mark.svg")
);

/// Return the private event index and its source freshness.
#[endpoint{method=GET,path="/v1/timeline"}]
async fn overview(
    r: RequestContext<Arc<Timeline>>,
) -> Result<dropshot::HttpResponseHeaders<dropshot::HttpResponseOk<Overview>>, HttpError> {
    ingress(&r)?;
    let data = r.context().overview().await.map_err(|_| failure())?;
    let mut reply = dropshot::HttpResponseHeaders::new_unnamed(dropshot::HttpResponseOk(data));
    reply.headers_mut().insert(
        "cache-control",
        http::HeaderValue::from_static("private, no-store"),
    );
    Ok(reply)
}
#[derive(Deserialize, JsonSchema)]
struct LocalClock {
    local: String,
}
#[derive(serde::Serialize, JsonSchema)]
struct Window {
    at: i64,
    clips: Vec<Clip>,
}
fn local_time(value: &str, tz: Tz, now: i64, days: u16) -> Option<i64> {
    let dt = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").ok()?;
    let at = tz.from_local_datetime(&dt).single()?.timestamp();
    (now - 86400 * i64::from(days) <= at && at <= now).then_some(at)
}
/// Inspect the ten minutes on either side of an explicit home-local time.
/// Only configured delivery cameras are eligible, never the entire archive.
#[endpoint{method=GET,path="/v1/delivery-window/{local}"}]
async fn delivery_window(
    r: RequestContext<Arc<Timeline>>,
    p: Path<LocalClock>,
) -> Result<dropshot::HttpResponseHeaders<dropshot::HttpResponseOk<Window>>, HttpError> {
    ingress(&r)?;
    let app = r.context();
    let (zone, cameras) = app.delivery_cameras().await;
    let at = local_time(
        &p.into_inner().local,
        zone.parse().map_err(|_| failure())?,
        crate::model::now(),
        app.options.days,
    )
    .ok_or_else(|| {
        HttpError::for_bad_request(
            None,
            "Choose an unambiguous local time in the recording window.".into(),
        )
    })?;
    let mut clips = vec![];
    for c in cameras {
        clips.extend(
            app.db
                .near(&c.entity, &c.nvr, at)
                .await
                .map_err(|_| failure())?,
        );
    }
    clips.sort_unstable_by_key(|c| (c.kind != "package", c.at.abs_diff(at)));
    let mut reply =
        dropshot::HttpResponseHeaders::new_unnamed(dropshot::HttpResponseOk(Window { at, clips }));
    reply.headers_mut().insert(
        "cache-control",
        http::HeaderValue::from_static("private, no-store"),
    );
    Ok(reply)
}
#[derive(Deserialize, JsonSchema)]
struct ClipPath {
    id: Uuid,
}
#[derive(Deserialize, JsonSchema)]
struct CameraPath {
    entity: String,
}
async fn lookup(r: &Request, id: Uuid) -> Result<Source, HttpError> {
    ingress(r)?;
    let app = r.context();
    let item = app
        .db
        .source(&id.to_string())
        .await
        .map_err(|_| failure())?
        .ok_or_else(miss)?;
    if !app.allowed(&item).await {
        return Err(miss());
    }
    Ok(item)
}

/// Retrieve a local keyframe or the original Protect thumbnail.
#[endpoint{method=GET,path="/v1/preview/{id}"}]
async fn frame(
    r: RequestContext<Arc<Timeline>>,
    p: Path<ClipPath>,
) -> Result<Response<Body>, HttpError> {
    let item = lookup(&r, p.into_inner().id).await?;
    let app = r.context();
    let bytes = app
        .media
        .image(&app.home, &item)
        .await
        .map_err(|_| miss())?;
    reply(bytes, "image/jpeg")
}
/// One current frame from a configured wildlife camera.
#[endpoint{method=GET,path="/v1/live/{entity}"}]
async fn live(
    r: RequestContext<Arc<Timeline>>,
    p: Path<CameraPath>,
) -> Result<Response<Body>, HttpError> {
    ingress(&r)?;
    let e = p.into_inner().entity;
    if !entity_id(&e) || r.context().camera(&e).await.is_none() {
        return Err(miss());
    }
    let bytes = media::image(&r.context().home, &format!("camera_proxy/{e}"))
        .await
        .map_err(|_| miss())?;
    reply(bytes, "image/jpeg")
}
/// Return one inclusive HTTP byte range, including the two-byte Safari probe.
fn bounds(header: &str, length: u64) -> Option<(u64, u64)> {
    let (a, b) = header.strip_prefix("bytes=")?.split_once('-')?;
    let last = length.checked_sub(1)?;
    if a.is_empty() {
        let count = b.parse::<u64>().ok()?;
        return (count > 0).then(|| (length.saturating_sub(count), last));
    }
    let start = a.parse::<u64>().ok()?;
    let end = if b.is_empty() {
        last
    } else {
        b.parse::<u64>().ok()?.min(last)
    };
    (start <= end).then_some((start, end))
}
/// Play a silent H.264 clip. The client never sees NVR credentials.
#[endpoint{method=GET,path="/v1/movie/{id}"}]
async fn movie(
    r: RequestContext<Arc<Timeline>>,
    p: Path<ClipPath>,
) -> Result<Response<Body>, HttpError> {
    let item = lookup(&r, p.into_inner().id).await?;
    let app = r.context();
    let path = app
        .media
        .movie(&app.home, &item)
        .await
        .map_err(|_| miss())?;
    let mut file = tokio::fs::File::open(path).await.map_err(|_| miss())?;
    let size = file.metadata().await.map_err(|_| miss())?.len();
    if size == 0 || size > 40 * 1024 * 1024 {
        return Err(miss());
    }
    let mut resp = response("video/mp4").header("accept-ranges", "bytes");
    let (start, end) = if let Some(range) = r.request.headers().get("range") {
        let Some((a, b)) = range.to_str().ok().and_then(|v| bounds(v, size)) else {
            return resp
                .status(416)
                .header("content-range", format!("bytes */{size}"))
                .body(Body::empty())
                .map_err(|_| failure());
        };
        resp = resp
            .status(206)
            .header("content-range", format!("bytes {a}-{b}/{size}"));
        (a, b)
    } else {
        (0, size - 1)
    };
    file.seek(std::io::SeekFrom::Start(start))
        .await
        .map_err(|_| miss())?;
    let mut data = vec![0_u8; (end - start + 1) as usize];
    file.read_exact(&mut data).await.map_err(|_| miss())?;
    resp.header("content-length", data.len())
        .body(data.into())
        .map_err(|_| failure())
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Review {
    /// Empty string restores the original machine identification.
    label: Option<String>,
    /// Keep the clip across normal cache expiry.
    favorite: Option<bool>,
}
/// Save or remove a private favorite, or correct a machine label.
#[endpoint{method=PATCH,path="/v1/clips/{id}"}]
async fn review(
    r: RequestContext<Arc<Timeline>>,
    p: Path<ClipPath>,
    input: TypedBody<Review>,
) -> Result<HttpResponseUpdatedNoContent, HttpError> {
    let item = lookup(&r, p.into_inner().id).await?;
    let body = input.into_inner();
    if (body.label.is_none() == body.favorite.is_none())
        || body
            .label
            .as_deref()
            .is_some_and(|l| trim_text(l, 64) != l || item.kind != "animal")
    {
        return Err(HttpError::for_bad_request(
            None,
            "Choose one favorite or label change (up to 64 characters).".into(),
        ));
    }
    let app = r.context();
    app.media
        .review(
            &app.home,
            &app.db,
            &item,
            body.label.as_deref(),
            body.favorite,
        )
        .await
        .map_err(|_| failure())?;
    Ok(HttpResponseUpdatedNoContent())
}
/// Schema for the installed build.
#[endpoint{method=GET,path="/openapi.json"}]
async fn schema(r: RequestContext<Arc<Timeline>>) -> Result<Response<Body>, HttpError> {
    ingress(&r)?;
    reply(
        openapi().map_err(|_| failure())?.to_string(),
        "application/json",
    )
}
pub fn description() -> Result<ApiDescription<Arc<Timeline>>> {
    let mut api = ApiDescription::new();
    let routes: [dropshot::ApiEndpoint<Arc<Timeline>>; 14] = [
        index.into(),
        kit_script.into(),
        kit_style.into(),
        app_script.into(),
        domain_script.into(),
        style.into(),
        mark.into(),
        overview.into(),
        delivery_window.into(),
        frame.into(),
        live.into(),
        movie.into(),
        review.into(),
        schema.into(),
    ];
    for endpoint in routes {
        api.register(endpoint).context("register route")?
    }
    Ok(api)
}
pub fn openapi() -> Result<serde_json::Value> {
    description()?.openapi("Timeline API",semver::Version::parse(env!("CARGO_PKG_VERSION"))?)
     .description("Event history, playback and reviewed animal sightings. Access through Home Assistant ingress only.")
     .json().map_err(Into::into)
}
pub fn serve(app: Arc<Timeline>) -> Result<HttpServer<Arc<Timeline>>> {
    let log = slog::Logger::root(slog::Discard, slog::o!());
    HttpServerStarter::new(
        &ConfigDropshot {
            bind_address: "0.0.0.0:8099".parse()?,
            default_request_body_max_bytes: 4096,
            ..Default::default()
        },
        description()?,
        app,
        &log,
    )
    .map_err(|e| anyhow!("start Timeline: {e}"))
    .map(HttpServerStarter::start)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_dates_respect_dst_and_retention() {
        let zone = chrono_tz::America::Chicago;
        let noon = crate::ha::parse_time("2026-11-01T18:00:00Z").unwrap();
        assert_eq!(
            local_time("2026-11-01T11:30", zone, noon, 5),
            Some(noon - 1800)
        );
        for v in [
            "2026-11-01T01:30",
            "2026-01-01T12:00",
            "2026-11-01T12:01",
            "2026-10-32T11:30",
            "",
        ] {
            assert!(local_time(v, zone, noon, 5).is_none());
        }
        assert!(local_time("2026-03-08T02:15", zone, noon, 365).is_none());
    }
    #[test]
    fn byte_ranges() {
        assert_eq!(bounds("bytes=0-1", 40), Some((0, 1)));
        assert_eq!(bounds("bytes=1-", 40), Some((1, 39)));
        assert_eq!(bounds("bytes=-5", 40), Some((35, 39)));
        assert_eq!(bounds("bytes=40-", 40), None);
        assert_eq!(bounds("bytes=2-7,8-10", 40), None);
        assert_eq!(bounds("bytes=-0", 40), None);
    }
    #[test]
    fn registers() {
        let paths = openapi().unwrap();
        assert!(paths["paths"]["/v1/timeline"]["get"].is_object());
    }
}
