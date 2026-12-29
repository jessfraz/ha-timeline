use crate::model::{Change, Clip, Delivery, Detection, Source, Task, now};
use anyhow::Result;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use std::{path::Path, time::Duration};
use uuid::Uuid;

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    pub async fn open(file: &Path) -> Result<Self> {
        let db = SqliteConnectOptions::new()
            .filename(file)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(8));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(db)
            .await?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }
    pub async fn cursor(&self, name: &str) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar("SELECT at FROM cursors WHERE name=?")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?)
    }
    pub async fn mark(&self, name: &str, t: i64) -> Result<()> {
        sqlx::query("INSERT INTO cursors(name,at) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET at=excluded.at").bind(name).bind(t).execute(&self.pool).await?;
        Ok(())
    }
    pub async fn observe(&self, rows: &[Change]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for r in rows {
            if r.seed {
                let old = sqlx::query_scalar::<_, String>(
                    "SELECT value FROM changes WHERE source=? AND at<=? ORDER BY at DESC LIMIT 1",
                )
                .bind(&r.source)
                .bind(r.at)
                .fetch_optional(&mut *tx)
                .await?;
                if old.as_deref() == Some(&r.value) {
                    continue;
                }
            }
            sqlx::query("INSERT INTO changes(source,name,area,at,value,seed) VALUES(?,?,?,?,?,?)
                ON CONFLICT(source,at) DO UPDATE SET name=excluded.name,area=excluded.area,value=excluded.value,seed=0 WHERE excluded.seed=0")
             .bind(&r.source).bind(&r.name).bind(&r.area).bind(r.at).bind(&r.value).bind(r.seed).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn changes(&self, from: i64) -> Result<Vec<Change>> {
        Ok(sqlx::query_as("SELECT source,name,area,at,value,seed FROM changes WHERE at>=? ORDER BY at DESC LIMIT 30000")
         .bind(from).fetch_all(&self.pool).await?)
    }
    pub async fn latest_before(&self, entity: &str, start: i64) -> Result<Option<Change>> {
        Ok(sqlx::query_as("SELECT source,name,area,at,value,seed FROM changes WHERE source=? AND at<? ORDER BY at DESC LIMIT 1")
         .bind(entity).bind(start).fetch_optional(&self.pool).await?)
    }
    pub async fn deliveries(&self, from: i64) -> Result<Vec<Delivery>> {
        Ok(
            sqlx::query_as("SELECT * FROM deliveries WHERE at>=? ORDER BY at DESC")
                .bind(from)
                .fetch_all(&self.pool)
                .await?,
        )
    }
    pub async fn packages(&self, from: i64, rows: &[Delivery]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM deliveries WHERE at>=?")
            .bind(from)
            .execute(&mut *tx)
            .await?;
        for row in rows {
            sqlx::query("INSERT OR REPLACE INTO deliveries VALUES(?,?,?,?,?)")
                .bind(&row.id)
                .bind(row.at)
                .bind(&row.title)
                .bind(&row.carrier)
                .bind(row.location_match)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn tasks(&self, from: i64) -> Result<Vec<Task>> {
        Ok(
            sqlx::query_as("SELECT * FROM completions WHERE at>=? ORDER BY at DESC")
                .bind(from)
                .fetch_all(&self.pool)
                .await?,
        )
    }
    pub async fn complete(&self, items: &[Task]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for t in items {
            sqlx::query("INSERT OR REPLACE INTO completions VALUES(?,?,?)")
                .bind(&t.id)
                .bind(t.at)
                .bind(&t.title)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn index(&self, clips: &[Detection]) -> Result<()> {
        if clips.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for c in clips {
            sqlx::query("INSERT INTO clips(id,camera,nvr,event,at,duration,kind,status,retry_at)
             VALUES(?,?,?,?,?,?,?,CASE WHEN ?='animal' THEN 'pending' ELSE 'native' END,?)
             ON CONFLICT(nvr,event) DO UPDATE SET
              duration=max(clips.duration,excluded.duration),
              at=CASE WHEN excluded.duration>0 THEN excluded.at ELSE clips.at END,
              kind=CASE WHEN excluded.kind!='animal' THEN excluded.kind ELSE clips.kind END,
              status=CASE WHEN excluded.kind!='animal' THEN 'native' ELSE clips.status END,
              retry_at=CASE WHEN clips.attempts=0 AND excluded.duration>0 THEN excluded.retry_at ELSE clips.retry_at END
              WHERE clips.status!='private'")
             .bind(Uuid::now_v7().to_string()).bind(&c.camera).bind(&c.nvr).bind(&c.event).bind(c.at)
             .bind(c.duration).bind(&c.kind).bind(&c.kind).bind(c.at+if c.duration>0{c.duration+4}else{55})
             .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn list(&self, from: i64) -> Result<Vec<Clip>> {
        Ok(sqlx::query_as("SELECT id,camera,at,duration,kind,status,label,score,count,correction,favorite,preview
            FROM clips WHERE (at>=? OR favorite=1) AND status!='private' ORDER BY at DESC LIMIT 30000")
            .bind(from).fetch_all(&self.pool).await?)
    }
    pub async fn near(&self, camera: &str, nvr: &str, at: i64) -> Result<Vec<Clip>> {
        // Directory entries are bounded to an hour. Include a clip whose
        // start precedes the window but whose tail overlaps it.
        Ok(sqlx::query_as(
            "SELECT id,camera,at,duration,kind,status,label,score,count,correction,favorite,preview
          FROM clips WHERE camera=? AND nvr=? AND at BETWEEN ? AND ? AND kind!='animal'
          AND status!='private' AND at+duration>=? ORDER BY at DESC",
        )
        .bind(camera)
        .bind(nvr)
        .bind(at - 4200)
        .bind(at + 600)
        .bind(at - 600)
        .fetch_all(&self.pool)
        .await?)
    }
    pub async fn source(&self, id: &str) -> Result<Option<Source>> {
        Ok(sqlx::query_as("SELECT id,camera,nvr,event,at,status,kind,favorite FROM clips WHERE id=? AND status!='private'")
           .bind(id).fetch_optional(&self.pool).await?)
    }
    pub async fn pending(&self) -> Result<Vec<Source>> {
        Ok(sqlx::query_as("SELECT id,camera,nvr,event,at,status,kind,favorite FROM clips WHERE kind='animal' AND status='pending' AND retry_at<=? ORDER BY at DESC LIMIT 500")
         .bind(now()).fetch_all(&self.pool).await?)
    }
    pub async fn retry(&self, id: &str) -> Result<()> {
        sqlx::query("UPDATE clips SET attempts=attempts+1,retry_at=?+60*(1 << attempts),status=CASE WHEN attempts>=5 THEN 'unreadable' ELSE status END WHERE id=? AND status='pending'")
          .bind(now()).bind(id).execute(&self.pool).await?;
        Ok(())
    }
    pub async fn identified(&self, id: &str, r: &crate::media::Identification) -> Result<bool> {
        let x=sqlx::query("UPDATE clips SET label=?,score=?,count=?,preview=?,status=? WHERE id=? AND kind='animal' AND status='pending'")
           .bind(&r.label).bind(r.score).bind(r.count).bind(!r.private)
           .bind(if r.private{"private"}else{"ready"}).bind(id).execute(&self.pool).await?;
        Ok(x.rows_affected() == 1)
    }
    pub async fn review(
        &self,
        id: &str,
        label: Option<&str>,
        favorite: Option<bool>,
    ) -> Result<()> {
        if let Some(f) = favorite {
            sqlx::query("UPDATE clips SET favorite=? WHERE id=? AND status!='private'")
                .bind(f)
                .bind(id)
                .execute(&self.pool)
                .await?;
        }
        if let Some(label) = label {
            sqlx::query("UPDATE clips SET correction=nullif(?,'') WHERE id=? AND kind='animal' AND status!='private'")
              .bind(label).bind(id).execute(&self.pool).await?;
        }
        Ok(())
    }
    pub async fn prune(&self, cutoff: i64) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let keys=sqlx::query_scalar("DELETE FROM clips WHERE favorite=0 AND ((kind!='animal' AND at<?) OR at<?) RETURNING id")
            .bind(cutoff).bind(now()-366*86400).fetch_all(&mut *tx).await?;
        // Preserve the last state before the cut for change reconstruction.
        sqlx::query("DELETE FROM changes WHERE at<? AND EXISTS (SELECT 1 FROM changes newer WHERE newer.source=changes.source AND newer.at>changes.at AND newer.at<?)")
          .bind(cutoff).bind(cutoff).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM deliveries WHERE at<?")
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM completions WHERE at<?")
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(keys)
    }
}
