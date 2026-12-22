//! Surface media (plan 1d Task 15): `media::stage` reads a VFS path under the fs grants, fetches
//! an `http(s)` URL through the runtime's egress (the `net:` grant, the SSRF filter) or decodes a
//! `data:` URL, sniffs the type from the bytes (F7), has the converter encode an image again,
//! and stages the result in `<cache>/media/`. It authorizes on every call (F8) and never asks.

use crate::common;

use common::within;

use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use common::test_config;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgb, RgbImage};
use pidroid_core::agent::{Agent, AgentConfig, AgentError};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::GrantScope;
use pidroid_core::media::{stage, MediaError, MediaKind};
use pidroid_core::policy::NoticeKind;
use test_support::{ScriptedServer, Step};

/// The media origin, rewritten to the media server.
const MEDIA: &str = "http://media.test";

fn config(dir: &Path, model: &ScriptedServer, media: &ScriptedServer) -> AgentConfig {
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites.push((MEDIA.into(), media.origin()));
    cfg.cache_dir = dir.join("cache");
    cfg
}

async fn start(cfg: AgentConfig) -> Agent {
    within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

fn allow_always(agent: &Agent, origin: &str) -> i64 {
    common::set_origin(&agent.grants(), origin, Mode::Allow, GrantScope::Always).unwrap()
}

/// A `w`×`h` PNG, red on the left half.
fn png(w: u32, h: u32) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, _| {
        if x < w / 2 {
            Rgb([255, 0, 0])
        } else {
            Rgb([0, 0, 255])
        }
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

/// A WAV file of `n` bytes in all (a RIFF/WAVE header, then zeros).
fn wav(n: usize) -> Vec<u8> {
    let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    b.resize(n, 0);
    b
}

fn served(body: Vec<u8>, content_type: &str) -> Vec<Step> {
    vec![
        Step::Header("content-type", content_type.to_string()),
        Step::Chunk(body),
        Step::End,
    ]
}

fn capability_notices(agent: &Agent) -> usize {
    agent
        .notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired)
        .count()
}

#[tokio::test]
async fn granted_url_staged() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    // Bytes after the PNG's end: decoders skip them, and the converter's encoding drops them.
    let mut body = png(40, 20);
    body.extend_from_slice(b"agent bytes past IEND");
    let media =
        ScriptedServer::start(vec![("/a.png", vec![served(body.clone(), "image/png")])]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    allow_always(&agent, MEDIA);
    let staged = within(
        "stage",
        stage(&agent, "http://media.test/a.png", MediaKind::Image),
    )
    .await
    .unwrap();
    assert!(
        staged.path.starts_with(dir.path().join("cache/media")),
        "{:?}",
        staged.path
    );
    assert_eq!(staged.path.extension().unwrap(), "png");
    assert_eq!(staged.mime, "image/png");
    // The converter's encoding of the served picture, never the served bytes themselves.
    let bytes = std::fs::read(&staged.path).unwrap();
    assert_eq!(staged.bytes, bytes.len() as u64);
    assert_ne!(bytes, body);
    assert!(!bytes.ends_with(b"agent bytes past IEND"));
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!(img.dimensions(), (40, 20));
    assert_eq!(img.to_rgb8().get_pixel(5, 5), &Rgb([255, 0, 0]));
    // Staged once: a second call is served from the cache.
    let again = stage(&agent, "http://media.test/a.png", MediaKind::Image)
        .await
        .unwrap();
    assert_eq!(again.path, staged.path);
    assert_eq!(media.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// Spec §10 ("surface image beacons"): an ungranted origin is never reached, and nothing asks.
#[tokio::test]
async fn ungranted_origin_no_egress() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![("/a.png", vec![served(png(4, 4), "image/png")])]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    let err = stage(&agent, "http://media.test/a.png?u=me", MediaKind::Image)
        .await
        .unwrap_err();
    assert_eq!(err, MediaError::Refused("http://media.test".into()));
    assert!(media.requests().is_empty());
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert_eq!(capability_notices(&agent), 1);
    within("close", agent.close()).await.unwrap();
}

/// H10, fix round 1: a granted image that redirects to an origin with no grant is refused
/// naming that origin (so the placeholder offers the Inbox), not with egress's "names no tool
/// call" hint glued to the path; the other origin is never reached.
#[tokio::test]
async fn redirect_to_ungranted_origin_names_it() {
    const OTHER: &str = "http://other.test";
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let other = ScriptedServer::start(vec![("/b.png", vec![served(png(4, 4), "image/png")])]).await;
    let media = ScriptedServer::start(vec![(
        "/a.png",
        vec![vec![Step::Redirect(302, format!("{OTHER}/b.png?u=me"))]],
    )])
    .await;
    let mut cfg = config(dir.path(), &model, &media);
    cfg.origin_rewrites.push((OTHER.into(), other.origin()));
    let agent = start(cfg).await;
    allow_always(&agent, MEDIA);
    let err = stage(&agent, "http://media.test/a.png", MediaKind::Image)
        .await
        .unwrap_err();
    assert_eq!(err, MediaError::Refused(OTHER.into()));
    assert_eq!(media.requests().len(), 1);
    assert!(other.requests().is_empty());
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// F8: a staged file is not shown again once its grant is revoked.
#[tokio::test]
async fn revoked_grant_not_served_from_cache() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![("/a.png", vec![served(png(4, 4), "image/png")])]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    let grant = allow_always(&agent, MEDIA);
    stage(&agent, "http://media.test/a.png", MediaKind::Image)
        .await
        .unwrap();
    agent.grants().revoke(grant).unwrap();
    let err = stage(&agent, "http://media.test/a.png", MediaKind::Image)
        .await
        .unwrap_err();
    assert_eq!(err, MediaError::Refused("http://media.test".into()));
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn vfs_path_staged_with_fs_grants() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    std::fs::write(dir.path().join("vfs/files/pic.png"), png(8, 8)).unwrap();
    let staged = stage(&agent, "/files/pic.png", MediaKind::Image)
        .await
        .unwrap();
    assert_eq!(staged.mime, "image/png");
    assert_eq!(image::open(&staged.path).unwrap().dimensions(), (8, 8));
    // `fs:/shared:read` asks by default: refused, whether or not the tree exists.
    let err = stage(&agent, "/shared/t/x.png", MediaKind::Image)
        .await
        .unwrap_err();
    assert_eq!(err, MediaError::Refused("/shared/t/x.png".into()));
    // Not a media folder.
    assert!(matches!(
        stage(&agent, "/extensions/x.png", MediaKind::Image).await,
        Err(MediaError::Failed(_))
    ));
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 3 for media: a granted hostname resolving to a private address is blocked.
#[tokio::test]
async fn private_address_blocked() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![]).await;
    let mut cfg = config(dir.path(), &model, &media);
    cfg.debug_dns_overrides = vec![("private.test".into(), "10.0.0.1".parse().unwrap())];
    let agent = start(cfg).await;
    allow_always(&agent, "http://private.test");
    let err = within(
        "stage",
        stage(&agent, "http://private.test/a.png", MediaKind::Image),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, MediaError::Failed(m) if m.starts_with("SsrfBlocked")),
        "{err:?}"
    );
    within("close", agent.close()).await.unwrap();
}

/// F7: the bytes decide the type, never the Content-Type; playlists are refused.
#[tokio::test]
async fn manifest_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![
        (
            "/v.mp4",
            vec![served(
                b"#EXTM3U\n#EXT-X-VERSION:3\nseg0.ts\n".to_vec(),
                "video/mp4",
            )],
        ),
        ("/p.html", vec![served(png(4, 4), "text/html")]),
    ])
    .await;
    let agent = start(config(dir.path(), &model, &media)).await;
    allow_always(&agent, MEDIA);
    let err = stage(&agent, "http://media.test/v.mp4", MediaKind::Video)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::WrongType(_)), "{err:?}");
    let staged = stage(&agent, "http://media.test/p.html", MediaKind::Image)
        .await
        .unwrap();
    assert_eq!(staged.path.extension().unwrap(), "png");
    // An image is not a video, nor a video an image.
    std::fs::write(dir.path().join("vfs/files/a.wav"), wav(64)).unwrap();
    assert!(matches!(
        stage(&agent, "/files/a.wav", MediaKind::Image).await,
        Err(MediaError::WrongType(_))
    ));
    let audio = stage(&agent, "/files/a.wav", MediaKind::Audio)
        .await
        .unwrap();
    assert_eq!(
        (audio.mime.as_str(), std::fs::read(&audio.path).unwrap()),
        ("audio/wav", wav(64))
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn caps() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    let mut big = png(4, 4);
    big.resize(17 << 20, 0);
    std::fs::write(dir.path().join("vfs/files/big.png"), big).unwrap();
    assert_eq!(
        stage(&agent, "/files/big.png", MediaKind::Image).await,
        Err(MediaError::TooLarge)
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn cache_evicts_oldest() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![]).await;
    let mut cfg = config(dir.path(), &model, &media);
    cfg.debug_media_cache_bytes = Some(1 << 20);
    let agent = start(cfg).await;
    for name in ["a", "b"] {
        std::fs::write(
            dir.path().join(format!("vfs/files/{name}.wav")),
            wav(600 << 10),
        )
        .unwrap();
    }
    let a = stage(&agent, "/files/a.wav", MediaKind::Audio)
        .await
        .unwrap();
    // Older by a minute, whatever the file system's timestamp resolution.
    let earlier = std::time::SystemTime::now() - Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&a.path)
        .unwrap()
        .set_modified(earlier)
        .unwrap();
    let b = stage(&agent, "/files/b.wav", MediaKind::Audio)
        .await
        .unwrap();
    assert!(!a.path.exists(), "the oldest staged file is removed");
    assert!(b.path.exists());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn data_url_staged() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    let b64 = base64::engine::general_purpose::STANDARD.encode(png(6, 3));
    let staged = stage(
        &agent,
        &format!("data:image/png;base64,{b64}"),
        MediaKind::Image,
    )
    .await
    .unwrap();
    assert_eq!(image::open(&staged.path).unwrap().dimensions(), (6, 3));
    let html = "data:text/html,%3Chtml%3E%3Cscript%3Ealert(1)%3C/script%3E";
    assert!(matches!(
        stage(&agent, html, MediaKind::Image).await,
        Err(MediaError::WrongType(_))
    ));
    within("close", agent.close()).await.unwrap();
}

/// M5: an edited file is staged again (its key names its modification time and size).
#[tokio::test]
async fn edited_file_restaged() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let media = ScriptedServer::start(vec![]).await;
    let agent = start(config(dir.path(), &model, &media)).await;
    let file = dir.path().join("vfs/files/pic.png");
    std::fs::write(&file, png(8, 8)).unwrap();
    let first = stage(&agent, "/files/pic.png", MediaKind::Image)
        .await
        .unwrap();
    std::fs::write(&file, png(12, 6)).unwrap();
    let second = stage(&agent, "/files/pic.png", MediaKind::Image)
        .await
        .unwrap();
    assert_ne!(first.path, second.path);
    assert_eq!(image::open(&second.path).unwrap().dimensions(), (12, 6));
    within("close", agent.close()).await.unwrap();
}

/// M4: a download that stalls is given up at its deadline (30 s for an image in the shipped
/// build; 1 s here through `debug_image_fetch_timeout`).
#[tokio::test]
async fn stalled_download_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let never = std::sync::Arc::new(tokio::sync::Notify::new());
    let mut body = png(4, 4);
    body.truncate(20);
    let media = ScriptedServer::start(vec![(
        "/slow.png",
        vec![vec![
            Step::Header("content-type", "image/png".into()),
            Step::Chunk(body),
            Step::Gate(never.clone()),
            Step::End,
        ]],
    )])
    .await;
    let mut cfg = config(dir.path(), &model, &media);
    cfg.debug_image_fetch_timeout = Some(Duration::from_secs(1));
    let agent = start(cfg).await;
    allow_always(&agent, MEDIA);
    let started = std::time::Instant::now();
    let err = within(
        "stage",
        stage(&agent, "http://media.test/slow.png", MediaKind::Image),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, MediaError::Failed(m) if m.contains("took over 1 s")),
        "{err:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    within("close", agent.close()).await.unwrap();
}

/// Task 2 (1d-R34): media downloads keep their bodies in a table of their own, so the runtime's
/// `fetch_read` cannot read (or `fetch_abort` end) an open Home image download by id.
#[tokio::test]
async fn media_bodies_are_not_runtime_bodies() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let gate = std::sync::Arc::new(tokio::sync::Notify::new());
    let body = png(8, 8);
    let (head, rest) = body.split_at(20);
    let media = ScriptedServer::start(vec![(
        "/home.png",
        vec![vec![
            Step::Header("content-type", "image/png".into()),
            Step::Chunk(head.to_vec()),
            Step::Gate(gate.clone()),
            Step::Chunk(rest.to_vec()),
            Step::End,
        ]],
    )])
    .await;
    let agent = std::sync::Arc::new(start(config(dir.path(), &model, &media)).await);
    allow_always(&agent, MEDIA);
    let staging = tokio::spawn({
        let agent = agent.clone();
        async move { stage(&agent, "http://media.test/home.png", MediaKind::Image).await }
    });
    within("the download", async {
        while media.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Past the headers: the body is open and stalled at the gate.
    tokio::time::sleep(Duration::from_millis(300)).await;
    for id in 1..=10 {
        let msg = pidroid_core::runtime::Message::json(serde_json::json!({ "id": id }).to_string());
        let read = tokio::time::timeout(
            Duration::from_secs(2),
            agent.debug_host_call("fetch_read", msg),
        )
        .await
        .unwrap_or_else(|_| panic!("fetch_read {id} reached the stalled media body"));
        let err = read.expect_err("no runtime body is open");
        assert!(
            err.starts_with("BadHandle") || err.contains("not_found"),
            "{id}: {err}"
        );
    }
    gate.notify_one();
    let staged = within("stage", staging).await.unwrap().unwrap();
    assert_eq!(staged.mime, "image/png");
    let agent = std::sync::Arc::into_inner(agent).unwrap();
    within("close", agent.close()).await.unwrap();
    // Its egress row is the media stage's.
    let store =
        pidroid_core::policy::PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let rows = store.audit_tail(100).unwrap();
    let egress: Vec<_> = rows.iter().filter(|r| r.kind == "Egress").collect();
    assert_eq!(egress.len(), 1, "{rows:?}");
    assert_eq!(egress[0].ext.as_deref(), Some("media"));
}
