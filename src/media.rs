//! Local video handling. Frames and the unmodified source live in a temporary
//! directory. A saved clip is a silent, browser-compatible H.264 MP4.
use crate::{
    ha::Home,
    model::{Options, Source, now, valid_id},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{fs, io::AsyncWriteExt, process::Command, sync::Mutex, time::timeout};

const MAX_INPUT: u64 = 128 * 1024 * 1024;
const MAX_OUTPUT: u64 = 40 * 1024 * 1024;
const MAX_SAVED: u64 = 4 * 1024 * 1024 * 1024;
#[derive(Deserialize, Debug)]
pub struct Identification {
    pub private: bool,
    pub label: Option<String>,
    pub score: Option<f64>,
    pub count: Option<i64>,
}
#[derive(Clone)]
pub struct Media {
    root: PathBuf,
    temp: PathBuf,
    python: PathBuf,
    worker: PathBuf,
    weights: PathBuf,
    convert: Arc<Mutex<()>>,
    save: Arc<Mutex<()>>,
}
impl Media {
    pub async fn new(
        root: &Path,
        python: PathBuf,
        worker: PathBuf,
        weights: PathBuf,
    ) -> Result<Self> {
        let temp = root.join("cache");
        for path in [
            root.join("saved"),
            root.join("stills"),
            temp.clone(),
            weights.clone(),
            root.join("worker"),
        ] {
            fs::create_dir_all(&path).await?;
        }
        Ok(Self {
            root: root.into(),
            temp,
            python,
            worker,
            weights,
            convert: Arc::new(Mutex::new(())),
            save: Arc::new(Mutex::new(())),
        })
    }
    fn child(&self) -> Command {
        let dir = self.root.join("worker");
        let mut cmd = Command::new(&self.python);
        cmd.env_clear()
            .env("HOME", &dir)
            .env("KAGGLEHUB_CACHE", dir.join("kaggle"))
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
            .env("OMP_NUM_THREADS", "2")
            .env("OPENBLAS_NUM_THREADS", "1")
            .env("MKL_NUM_THREADS", "2")
            .env("PYTORCH_ENABLE_MPS_FALLBACK", "1")
            .arg(&self.worker)
            .arg("--weights")
            .arg(&self.weights);
        cmd
    }
    pub async fn prepare(&self) -> Result<()> {
        execute(self.child().arg("--prepare"), 900).await
    }
    fn path(&self, dir: &str, id: &str, suffix: &str) -> PathBuf {
        self.root.join(dir).join(format!("{id}.{suffix}"))
    }
    pub fn still(&self, id: &str) -> PathBuf {
        self.path("stills", id, "jpg")
    }
    pub fn saved(&self, id: &str) -> PathBuf {
        self.path("saved", id, "mp4")
    }
    pub async fn clean(&self, removed: &[String]) -> Result<()> {
        for id in removed.iter().filter(|s| valid_id(s)) {
            remove(&self.still(id)).await?;
            remove(&self.saved(id)).await?;
        }
        let mut entries = fs::read_dir(&self.temp).await?;
        while let Some(e) = entries.next_entry().await? {
            let m = e.metadata().await?;
            if m.modified()?.elapsed().unwrap_or_default().as_secs() > 24 * 3600 {
                if m.is_file() {
                    remove(&e.path()).await?
                } else if m.is_dir() && e.file_name().to_string_lossy().starts_with("work-") {
                    fs::remove_dir_all(e.path()).await?
                }
            }
        }
        Ok(())
    }
    async fn download(&self, home: &Home, item: &Source, target: &Path) -> Result<()> {
        ensure!(
            valid_id(&item.event) && valid_id(&item.nvr),
            "invalid media source"
        );
        let mut r = home
            .get(&format!("unifiprotect/video/{}/{}", item.nvr, item.event))
            .await?;
        ensure!(
            r.content_length().unwrap_or_default() <= MAX_INPUT,
            "source too large"
        );
        let mut file = fs::File::create_new(target).await?;
        let mut bytes = 0;
        while let Some(chunk) = r.chunk().await? {
            bytes += chunk.len() as u64;
            ensure!(bytes <= MAX_INPUT, "source too large");
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        ensure!(bytes > 256, "invalid clip");
        Ok(())
    }
    pub async fn image(&self, home: &Home, item: &Source) -> Result<Vec<u8>> {
        let path = self.still(&item.id);
        if path.is_file() {
            return Ok(fs::read(path).await?);
        }
        ensure!(
            valid_id(&item.nvr) && valid_id(&item.event),
            "invalid thumbnail"
        );
        image(
            home,
            &format!("unifiprotect/thumbnail/{}/{}", item.nvr, item.event),
        )
        .await
    }
    async fn transcode(&self, input: &Path, id: &str) -> Result<PathBuf> {
        let tmp = input.with_file_name("silent.mp4");
        let output = self.path("cache", id, "mp4");
        execute(
            ffmpeg(input)
                .args([
                    "-t",
                    "90",
                    "-vf",
                    "scale=w='min(1280,iw)':h=-2:flags=bicubic,fps=20",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-threads",
                    "2",
                    "-crf",
                    "22",
                    "-maxrate",
                    "2800k",
                    "-bufsize",
                    "5600k",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&tmp),
            150,
        )
        .await?;
        let size = fs::metadata(&tmp).await?.len();
        ensure!((512..=MAX_OUTPUT).contains(&size), "unexpected movie size");
        fs::rename(tmp, &output).await?;
        Ok(output)
    }
    async fn cache_budget(&self) -> Result<()> {
        let mut entries = fs::read_dir(&self.temp).await?;
        let mut files = vec![];
        let mut size = MAX_OUTPUT;
        while let Some(e) = entries.next_entry().await? {
            let m = e.metadata().await?;
            if m.is_file() && e.path().extension().is_some_and(|s| s == "mp4") {
                size += m.len();
                files.push((m.modified()?, m.len(), e.path()));
            }
        }
        files.sort_unstable();
        for (_, len, path) in files {
            if size <= 768 * 1024 * 1024 {
                break;
            }
            remove(&path).await?;
            size -= len;
        }
        Ok(())
    }
    pub async fn movie(&self, home: &Home, item: &Source) -> Result<PathBuf> {
        let saved = self.saved(&item.id);
        if item.favorite && saved.is_file() {
            return Ok(saved);
        }
        let path = self.path("cache", &item.id, "mp4");
        if path.is_file() {
            return Ok(path);
        }
        let _permit = self.convert.lock().await;
        if path.is_file() {
            return Ok(path);
        }
        self.cache_budget().await?;
        let temp = tempfile::Builder::new()
            .prefix("work-")
            .tempdir_in(&self.temp)?;
        let input = temp.path().join("source.mp4");
        self.download(home, item, &input).await?;
        self.transcode(&input, &item.id).await
    }
    pub async fn review(
        &self,
        home: &Home,
        db: &Store,
        item: &Source,
        label: Option<&str>,
        favorite: Option<bool>,
    ) -> Result<()> {
        let _lock = self.save.lock().await;
        let saved = self.saved(&item.id);
        if favorite == Some(true) && !saved.is_file() {
            let path = self.movie(home, item).await?;
            let mut entries = fs::read_dir(self.root.join("saved")).await?;
            let mut size = fs::metadata(&path).await?.len();
            while let Some(e) = entries.next_entry().await? {
                size += e.metadata().await?.len()
            }
            ensure!(size <= MAX_SAVED, "saved clip limit");
            let staged = saved.with_extension("pending");
            fs::copy(&path, &staged).await?;
            fs::rename(staged, &saved).await?;
        }
        db.review(&item.id, label, favorite).await?;
        if favorite == Some(false) {
            remove(&saved).await?
        }
        Ok(())
    }
    pub async fn analyze(&self, home: &Home, db: &Store, item: &Source, o: &Options) -> Result<()> {
        let tmp = tempfile::Builder::new()
            .prefix("work-")
            .tempdir_in(&self.temp)?;
        let input = tmp.path().join("source.mp4");
        self.download(home, item, &input).await?;
        let mut probe = Command::new("ffprobe");
        probe
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
            ])
            .arg(&input)
            .kill_on_drop(true);
        let dur = timeout(Duration::from_secs(15), probe.output()).await??;
        let seconds = std::str::from_utf8(&dur.stdout)?.trim().parse::<f64>()?;
        ensure!(seconds.is_finite() && seconds > 0., "invalid duration");
        let rate = (9.0 / seconds.min(90.)).clamp(0.1, 6.);
        let filter = format!("fps={rate:.6}:round=up,scale='min(iw,1920)':-2");
        execute(
            ffmpeg(&input)
                .args([
                    "-vf",
                    &filter,
                    "-frames:v",
                    "9",
                    "-threads",
                    "2",
                    "-q:v",
                    "2",
                ])
                .arg(tmp.path().join("frame-%03d.jpg")),
            160,
        )
        .await?;
        let mut cmd = self.child();
        cmd.arg("--frames")
            .arg(tmp.path())
            .arg("--country")
            .arg(&o.country)
            .arg("--region")
            .arg(&o.region);
        execute(&mut cmd, 300).await?;
        let r: Identification =
            serde_json::from_slice(&fs::read(tmp.path().join("result.json")).await?)?;
        if !r.private {
            let _permit = self.convert.lock().await;
            self.cache_budget().await?;
            self.transcode(&input, &item.id).await?;
            fs::rename(tmp.path().join("best.jpg"), self.still(&item.id)).await?;
        }
        let new = db.identified(&item.id, &r).await?;
        if new
            && !r.private
            && let Some(name) = &r.label
            && r.score.is_some_and(|score| score >= 0.84)
            && o.rare_species.iter().any(|s| s.eq_ignore_ascii_case(name))
        {
            let key = format!("seen:{name}");
            let previous = db.cursor(&key).await?.unwrap_or_default();
            if item.at > previous {
                db.mark(&key, item.at).await?;
            }
            if item.at - previous > 90 * 86400
                && (0..=240).contains(&(now() - item.at))
                && !o.rare_notify.is_empty()
            {
                let _ = home
                    .notify(
                        &o.rare_notify,
                        "Wildlife TV",
                        &format!("Possible {name}. Open Timeline to review the clip."),
                        "timeline-wildlife",
                    )
                    .await;
            }
        }
        Ok(())
    }
}
async fn remove(p: &Path) -> Result<()> {
    match fs::remove_file(p).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub async fn image(home: &Home, path: &str) -> Result<Vec<u8>> {
    let mut res = home.get(path).await?;
    let mut buf = Vec::new();
    while let Some(bytes) = res.chunk().await? {
        ensure!(buf.len() + bytes.len() <= 12_000_000, "snapshot too large");
        buf.extend_from_slice(&bytes);
    }
    ensure!(buf.starts_with(&[0xff, 0xd8, 0xff]), "unexpected image");
    Ok(buf)
}
fn ffmpeg(input: &Path) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-threads",
            "2",
            "-filter_threads",
            "2",
            "-i",
        ])
        .arg(input)
        .args(["-an", "-sn", "-dn", "-map_metadata", "-1"]);
    cmd
}
async fn execute(command: &mut Command, seconds: u64) -> Result<()> {
    let status = timeout(
        Duration::from_secs(seconds),
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await
    .context("worker exceeded time budget")??;
    ensure!(status.success(), "worker step failed");
    Ok(())
}
