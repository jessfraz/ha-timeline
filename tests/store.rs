use timeline::{
    media::Identification,
    model::{Change, Delivery, Detection, now},
    store::Store,
};

#[tokio::test]
async fn state_and_reviews_survive_reconnects() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("db");
    let db = Store::open(&path).await?;
    let at = now() - 200;
    let c = Change {
        source: "cover.test".into(),
        name: "Shop".into(),
        at,
        value: "open".into(),
        area: "shop".into(),
        seed: false,
    };
    db.observe(&[
        c.clone(),
        Change {
            seed: true,
            at: at + 5,
            ..c.clone()
        },
        c,
    ])
    .await?;
    assert_eq!(db.changes(0).await?.len(), 1);
    let mut d = Detection {
        camera: "camera.field".into(),
        nvr: "one".into(),
        event: "demo".into(),
        at,
        duration: 0,
        kind: "animal".into(),
    };
    db.index(std::slice::from_ref(&d)).await?;
    let id = db.pending().await?[0].id.clone();
    db.identified(
        &id,
        &Identification {
            private: false,
            label: Some("boar".into()),
            score: Some(0.92),
            count: Some(1),
        },
    )
    .await?;
    db.review(&id, Some("deer"), Some(true)).await?;
    d.duration = 17;
    db.index(std::slice::from_ref(&d)).await?;
    d.nvr = "two".into();
    db.index(&[d]).await?;
    let again = Store::open(&path).await?;
    let rows = again.list(0).await?;
    assert_eq!(rows.len(), 2);
    let r = rows.iter().find(|x| x.id == id).unwrap();
    assert_eq!(r.label.as_deref(), Some("boar"));
    assert_eq!(r.correction.as_deref(), Some("deer"));
    assert_eq!(r.duration, 17);
    assert_eq!(again.pending().await?.len(), 1);
    assert_eq!(again.list(now()).await?.len(), 1);
    assert!(again.source(&id).await?.unwrap().favorite);
    Ok(())
}
#[tokio::test]
async fn private_detections_never_leak_in_queries() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(&dir.path().join("db")).await?;
    let d = Detection {
        camera: "camera.field".into(),
        nvr: "one".into(),
        event: "demo".into(),
        at: now() - 100,
        duration: 6,
        kind: "animal".into(),
    };
    db.index(std::slice::from_ref(&d)).await?;
    let id = db.pending().await?[0].id.clone();
    db.identified(
        &id,
        &Identification {
            private: true,
            label: None,
            score: None,
            count: None,
        },
    )
    .await?;
    db.index(std::slice::from_ref(&d)).await?;
    // A later directory listing may include an additional detection type.
    db.index(&[Detection {
        kind: "person".into(),
        ..d
    }])
    .await?;
    assert!(db.source(&id).await?.is_none());
    assert!(db.list(0).await?.is_empty());
    Ok(())
}
#[tokio::test]
async fn corrections_do_not_duplicate_deliveries() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(&dir.path().join("db")).await?;
    let mut d = Delivery {
        id: "parcel".into(),
        at: now() - 500,
        title: "Parcel".into(),
        carrier: "Post".into(),
        location_match: true,
    };
    db.packages(0, std::slice::from_ref(&d)).await?;
    d.at += 30;
    db.packages(0, &[d]).await?;
    assert_eq!(db.deliveries(0).await?.len(), 1);
    db.packages(0, &[]).await?;
    assert!(db.deliveries(0).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn parcel_search_uses_window_overlap_and_recorder_identity() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(&dir.path().join("db")).await?;
    let at = now() - 86400;
    let mut detections = vec![];
    for (index, (t, kind, camera, recorder)) in [
        (-616, "person", "a", "hub"),
        (-615, "person", "a", "hub"),
        (600, "vehicle", "a", "hub"),
        (601, "package", "a", "hub"),
        (0, "person", "b", "hub"),
        (0, "animal", "a", "hub"),
        (0, "person", "a", "old"),
    ]
    .into_iter()
    .enumerate()
    {
        detections.push(Detection {
            camera: camera.into(),
            nvr: recorder.into(),
            event: index.to_string(),
            at: at + t,
            duration: 15,
            kind: kind.into(),
        });
    }
    db.index(&detections).await?;
    let hits = db.near("a", "hub", at).await?;
    assert_eq!(
        hits.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(),
        vec!["vehicle", "person"]
    );
    Ok(())
}
