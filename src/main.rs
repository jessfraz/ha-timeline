use anyhow::Result;
use clap::Parser;
use std::{path::PathBuf, sync::Arc};
use timeline::{collector::Timeline, ha::Home, media::Media, model::Options, store::Store};

/// Timeline: read-only Home Assistant events and camera encounters.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long, default_value = "/data/options.json")]
    options: PathBuf,
    #[arg(long, default_value = "/data")]
    data: PathBuf,
    #[arg(long, default_value = "/opt/timeline/.venv/bin/python")]
    python: PathBuf,
    #[arg(long, default_value = "/opt/timeline/worker/identify.py")]
    worker: PathBuf,
    #[arg(long)]
    weights: Option<PathBuf>,
    /// Read once using HOME_ASSISTANT_URL and HOME_ASSISTANT_TOKEN, no listener.
    #[arg(long)]
    probe: bool,
    #[arg(long)]
    openapi: bool,
    /// Analyze one pending clip during a local probe.
    #[arg(long, requires = "probe")]
    analyze_one: bool,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    if args.openapi {
        println!(
            "{}",
            serde_json::to_string_pretty(&timeline::api::openapi()?)?
        );
        return Ok(());
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut o = Options::load(&args.options)?;
    let home = if args.probe {
        o.rare_notify.clear();
        Home::local()?
    } else {
        Home::supervisor()?
    };
    let media = Media::new(
        &args.data,
        args.python,
        args.worker,
        args.weights.unwrap_or_else(|| args.data.join("models")),
    )
    .await?;
    let db = Store::open(&args.data.join("timeline.sqlite3")).await?;
    let app = Arc::new(Timeline::new(db, home, o, media));
    if args.probe {
        app.refresh(true).await?;
        if args.analyze_one {
            app.media.prepare().await?;
            app.classify_one().await?;
        }
        let d = app.overview().await?;
        println!(
            "{}",
            serde_json::json!({"cameras":d.cameras.len(),"deliveries":d.deliveries.len(),"matched":d.deliveries.iter().filter(|p|p.location_match).count(),"changes":d.changes.len(),"wildlife":d.clips.iter().filter(|c|c.kind=="animal").count(),"clips":d.clips.len(),"tasks":d.tasks.len(),"windows":d.walk.map(|w|w.windows.len()),"energy":d.energy,"status":d.status})
        );
        return Ok(());
    }
    let server = timeline::api::serve(app.clone())?;
    let handles = app.start();
    eprintln!("Timeline ready on Supervisor ingress");
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! { _=tokio::signal::ctrl_c()=>{}, _=terminate.recv()=>{} }
    for task in handles {
        task.abort()
    }
    server
        .close()
        .await
        .map_err(|_| anyhow::anyhow!("shutdown failed"))?;
    Ok(())
}
