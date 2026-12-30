//! Attachments (plan 1d Tasks 11, 11b; share-in is deferred to after v1): files Kotlin staged
//! move into `/inbox` under a sanitized name (Review Focus 2) and only from the staging
//! directory (F3); a submission's images reach the model fitted by pi-durable's `fitImage`
//! through the host processor (`image_prepare`, decoded in the converter's child process), other
//! files as path lines; `read` and every tool result fit images too (`createReadTool({ images
//! })`, `createFitImagesExtension`); each request's images stay within the `image-budget`.

use crate::common;

use common::{script, tool_call_sse, within};

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use common::test_config;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgb, RgbImage};
use pidroid_core::agent::{AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// The first listed conversation (Durable's root, 1, is hidden: Task 0).
const FIRST: &str = "2";

/// The model: `first` (a tool call) if given, then the hello fixture for every request.
async fn model(first: Option<(&str, Value)>) -> ScriptedServer {
    let mut scripts: Vec<Vec<Step>> = first
        .iter()
        .map(|(tool, input)| script(&tool_call_sse(tool, input)))
        .collect();
    scripts.extend((0..4).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// `<dir>/data` and `<dir>/cache/attachments-staging`.
struct Dirs {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    staging: PathBuf,
}

fn dirs() -> Dirs {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let staging = tmp.path().join("cache/attachments-staging");
    std::fs::create_dir_all(&staging).unwrap();
    Dirs {
        _tmp: tmp,
        data,
        staging,
    }
}

fn app_with(d: &Dirs, agent: AgentConfig) -> Arc<App> {
    let mut cfg = AppConfig::new(agent, RecordingPlatform::new());
    cfg.attachments_staging = Some(d.staging.clone());
    App::new(cfg)
}

/// The converter's deadline for `hostile_images_bounded` (shipped: `PREPARE_TIMEOUT`, 10 s).
const PREPARE_DEADLINE: Duration = Duration::from_secs(3);

async fn started(d: &Dirs, server: &ScriptedServer, debug_tools: bool) -> Arc<App> {
    let mut agent = test_config(&d.data, &server.origin());
    agent.debug_tools = debug_tools;
    started_with(d, agent).await
}

async fn started_with(d: &Dirs, agent: AgentConfig) -> Arc<App> {
    let app = app_with(d, agent);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Stages `bytes` as Kotlin does: a generated name directly inside the staging directory.
fn stage(d: &Dirs, bytes: &[u8]) -> PathBuf {
    let f = tempfile::Builder::new()
        .prefix("att")
        .tempfile_in(&d.staging)
        .unwrap();
    let (_, path) = f.keep().unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Every file and directory under `root`, relative.
fn tree(root: &Path) -> BTreeSet<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .map(|e| e.path().strip_prefix(root).unwrap().to_path_buf())
        .collect()
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, y| Rgb([(x % 256) as u8, (y % 256) as u8, 128]));
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
        .unwrap();
    out
}

fn png_of(img: RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

/// A noisy PNG: it hardly compresses.
fn noisy_png(w: u32, h: u32) -> Vec<u8> {
    let mut s: u32 = 0x9E37_79B9;
    png_of(RgbImage::from_fn(w, h, |_, _| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        Rgb([s as u8, (s >> 8) as u8, (s >> 16) as u8])
    }))
}

fn body(server: &ScriptedServer, i: usize) -> Value {
    serde_json::from_slice(&server.requests()[i].body).unwrap()
}

/// The content blocks of request `i`'s last user message.
fn last_user_content(server: &ScriptedServer, i: usize) -> Vec<Value> {
    let b = body(server, i);
    let user = b["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .unwrap()
        .clone();
    match &user["content"] {
        Value::Array(a) => a.clone(),
        Value::String(s) => vec![json!({"type": "text", "text": s})],
        other => panic!("content {other}"),
    }
}

/// `(media type, decoded image)` of an Anthropic image block.
fn image_of(block: &Value) -> (String, DynamicImage) {
    let src = &block["source"];
    let data = base64::engine::general_purpose::STANDARD
        .decode(src["data"].as_str().unwrap())
        .unwrap();
    (
        src["media_type"].as_str().unwrap().to_string(),
        image::load_from_memory(&data).unwrap(),
    )
}

fn text_of(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .map(|b| b["text"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

fn images_in(blocks: &[Value]) -> Vec<&Value> {
    blocks.iter().filter(|b| b["type"] == "image").collect()
}

#[tokio::test]
async fn import_sanitizes_names() {
    let d = dirs();
    let app = app_with(&d, test_config(&d.data, "http://127.0.0.1:9"));
    std::fs::create_dir_all(d.data.join("policy")).unwrap();
    std::fs::write(d.data.join("policy/policy.db"), "secret").unwrap();
    let before = tree(&d.data);
    let emoji = "😀".repeat(75);
    let cases: [(&str, &str); 5] = [
        ("../../policy/policy.db", "policy.db"),
        ("a\u{202E}gpj.exe", "agpj.exe"),
        (&emoji, ""),
        ("", "file"),
        (".hidden", "hidden"),
    ];
    for (name, want) in cases {
        let src = stage(&d, b"content");
        let path = within(
            "import",
            app.import_attachment("attachments", FIRST, name, &src),
        )
        .await
        .unwrap_or_else(|e| panic!("{name:?}: {e}"));
        let segs: Vec<&str> = path.split('/').collect();
        assert_eq!(&segs[..4], ["", "inbox", "attachments", FIRST], "{path}");
        assert_eq!(segs.len(), 6, "{path}");
        let stamp = segs[4];
        assert!(
            stamp.len() == 20 && stamp.as_bytes()[8] == b'-' && stamp.as_bytes()[15] == b'-',
            "stamp {stamp}"
        );
        let landed = segs[5];
        if want.is_empty() {
            assert!(landed.len() <= 120 && !landed.is_empty(), "{landed}");
            assert!(landed.chars().all(|c| c == '😀'));
        } else {
            assert_eq!(landed, want);
        }
        let on_disk = d.data.join("vfs").join(&path[1..]);
        assert_eq!(std::fs::read(&on_disk).unwrap(), b"content");
        assert!(!src.exists(), "the staged file moved");
    }
    // Nothing outside vfs/inbox/attachments changed (the policy file included).
    let added: Vec<PathBuf> = tree(&d.data).difference(&before).cloned().collect();
    assert!(!added.is_empty());
    for p in &added {
        assert!(
            p.starts_with("vfs/inbox/attachments")
                || p == Path::new("vfs")
                || p == Path::new("vfs/inbox"),
            "written outside the inbox: {p:?}"
        );
    }
    assert_eq!(
        std::fs::read(d.data.join("policy/policy.db")).unwrap(),
        b"secret"
    );
    // Another kind (`shared` included: share-in is deferred to after v1) is refused.
    for kind in ["files", "shared"] {
        let src = stage(&d, b"x");
        assert!(matches!(
            app.import_attachment(kind, FIRST, "n.txt", &src).await,
            Err(AppError::Invalid(_))
        ));
        assert!(src.exists());
    }
}

#[tokio::test]
async fn image_reaches_model_fitted() {
    let d = dirs();
    let server = model(None).await;
    let app = started(&d, &server, false).await;
    let src = stage(&d, &jpeg(4000, 3000));
    let path = app
        .import_attachment("attachments", FIRST, "IMG_0001.jpg", &src)
        .await
        .unwrap();
    let out = within(
        "submit",
        app.submit_text("what is this", vec![path.clone()]),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let blocks = last_user_content(&server, 0);
    let images = images_in(&blocks);
    assert_eq!(images.len(), 1, "{blocks:?}");
    let (mime, img) = image_of(images[0]);
    assert_eq!(mime, "image/jpeg");
    let (w, h) = img.dimensions();
    assert!(w <= 2000 && h <= 1500, "{w}x{h}");
    let text = text_of(&blocks);
    assert!(text.starts_with("what is this\n"), "{text}");
    assert!(
        text.contains("Resized from 4000x3000 to 2000x1500. Multiply coordinates by 2.00 to map them to the original."),
        "{text}"
    );
    assert!(
        text.contains(&format!("Attached image: {path} (")),
        "{text}"
    );
    assert!(path.starts_with("/inbox/attachments/2/"));
    // The feed shows the input (a `pidroid.user-input` entry) as a user entry, its path lines
    // naming the attachment.
    let mut rx = app.watch_conversation();
    let user = within("feed", async {
        loop {
            let snap = rx.borrow_and_update().clone();
            if let Some(i) = snap
                .items
                .iter()
                .find(|i| i.text.starts_with("what is this"))
            {
                return i.clone();
            }
            rx.changed().await.unwrap();
        }
    })
    .await;
    assert!(
        user.text.contains("Attached image: /inbox/attachments/"),
        "{}",
        user.text
    );
}

#[tokio::test]
async fn damaged_image_omitted() {
    let d = dirs();
    let server = model(None).await;
    let app = started(&d, &server, false).await;
    let png = png_of(RgbImage::from_pixel(64, 64, Rgb([1, 2, 3])));
    let src = stage(&d, &png[..png.len() / 2]);
    let path = app
        .import_attachment("attachments", FIRST, "broken.png", &src)
        .await
        .unwrap();
    within("submit", app.submit_text("see", vec![path.clone()]))
        .await
        .unwrap();
    let blocks = last_user_content(&server, 0);
    assert!(images_in(&blocks).is_empty(), "{blocks:?}");
    let text = text_of(&blocks);
    assert!(
        text.contains("An image (image/png) cannot be prepared for the model and was left out."),
        "{text}"
    );
    assert!(text.contains(&format!("Attached file: {path} (")), "{text}");
}

#[tokio::test]
async fn file_is_a_path_line() {
    let d = dirs();
    let server = model(None).await;
    let app = started(&d, &server, false).await;
    let src = stage(&d, b"%PDF-1.7\n% a report\n");
    let path = app
        .import_attachment("attachments", FIRST, "report.pdf", &src)
        .await
        .unwrap();
    within("submit", app.submit_text("summarize", vec![path.clone()]))
        .await
        .unwrap();
    let blocks = last_user_content(&server, 0);
    assert!(images_in(&blocks).is_empty());
    assert_eq!(
        text_of(&blocks),
        format!("summarize\nAttached file: {path} (20 bytes)")
    );
}

/// The image blocks of request `i`'s tool result.
fn tool_result_images(server: &ScriptedServer, i: usize) -> Vec<Value> {
    let blocks = last_user_content(server, i);
    let result = blocks
        .iter()
        .find(|b| b["type"] == "tool_result")
        .unwrap_or_else(|| panic!("no tool result in {blocks:?}"));
    result["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "image")
        .cloned()
        .collect()
}

#[tokio::test]
async fn read_tool_shrinks_large_image() {
    let d = dirs();
    let server = model(Some(("read", json!({"path": "/files/big.png"})))).await;
    let app = started(&d, &server, false).await;
    let png = noisy_png(1300, 1300);
    assert!(png.len() > 5_000_000, "{} bytes", png.len());
    std::fs::write(d.data.join("vfs/files/big.png"), &png).unwrap();
    within("submit", app.submit_text("look at big.png", vec![]))
        .await
        .unwrap();
    let images = tool_result_images(&server, 1);
    assert_eq!(images.len(), 1);
    let data = images[0]["source"]["data"].as_str().unwrap();
    assert!(data.len() <= 4_718_592, "{} bytes of base64", data.len());
    let (mime, img) = image_of(&images[0]);
    assert_eq!(mime, "image/jpeg");
    assert!(img.width() <= 2000 && img.height() <= 2000);
}

#[tokio::test]
async fn tool_results_fitted() {
    let d = dirs();
    let server = model(Some(("debug_image", json!({"path": "/files/shot.png"})))).await;
    let app = started(&d, &server, true).await;
    std::fs::write(
        d.data.join("vfs/files/shot.png"),
        png_of(RgbImage::from_pixel(3000, 3000, Rgb([10, 200, 30]))),
    )
    .unwrap();
    within("submit", app.submit_text("take a screenshot", vec![]))
        .await
        .unwrap();
    let images = tool_result_images(&server, 1);
    assert_eq!(images.len(), 1);
    let (mime, img) = image_of(&images[0]);
    assert_eq!(mime, "image/png");
    assert_eq!(img.dimensions(), (2000, 2000));
}

#[tokio::test]
async fn bad_attachment_paths_refused() {
    let d = dirs();
    let server = model(None).await;
    let app = started(&d, &server, false).await;
    std::fs::write(d.data.join("vfs/files/x"), "x").unwrap();
    let src = stage(&d, b"ok");
    let good = app
        .import_attachment("attachments", FIRST, "ok.txt", &src)
        .await
        .unwrap();
    for bad in [
        "/files/x".to_string(),
        "/inbox/../files/x".to_string(),
        format!("{good}-missing"),
    ] {
        let res = within("submit", app.submit_text("hi", vec![bad.clone()])).await;
        assert!(matches!(res, Err(AppError::Invalid(_))), "{bad}: {res:?}");
    }
    assert!(server.requests().is_empty(), "nothing was submitted");
}

#[tokio::test]
async fn more_than_eight_attachments_submit() {
    let d = dirs();
    let server = model(None).await;
    let app = started(&d, &server, false).await;
    let mut paths = Vec::new();
    for i in 0..20 {
        let src = stage(&d, b"ok");
        paths.push(
            app.import_attachment("attachments", FIRST, &format!("f{i}.txt"), &src)
                .await
                .unwrap(),
        );
    }
    within("submit", app.submit_text("all", paths.clone()))
        .await
        .unwrap();
    let text = text_of(&last_user_content(&server, 0));
    for path in &paths {
        assert!(text.contains(&format!("Attached file: {path} (")), "{text}");
    }
}

#[tokio::test]
async fn large_file_imports() {
    let d = dirs();
    let app = app_with(&d, test_config(&d.data, "http://127.0.0.1:9"));
    let src = stage(&d, b"");
    std::fs::File::options()
        .write(true)
        .open(&src)
        .unwrap()
        .set_len((64 << 20) + 1)
        .unwrap();
    let path = app
        .import_attachment("attachments", FIRST, "big.bin", &src)
        .await
        .unwrap();
    let placed = d.data.join("vfs").join(&path[1..]);
    assert_eq!(std::fs::metadata(placed).unwrap().len(), (64 << 20) + 1);
    assert!(!src.exists(), "moved");
}

#[tokio::test]
async fn a_failed_import_removes_the_staged_file() {
    let d = dirs();
    let app = app_with(&d, test_config(&d.data, "http://127.0.0.1:9"));
    // A file where the inbox directory goes.
    let kind_dir = d.data.join("vfs/inbox/attachments");
    std::fs::create_dir_all(&kind_dir).unwrap();
    std::fs::write(kind_dir.join(FIRST), "in the way").unwrap();
    let src = stage(&d, b"x");
    let res = app
        .import_attachment("attachments", FIRST, "n.txt", &src)
        .await;
    assert!(matches!(res, Err(AppError::Io(_))), "{res:?}");
    assert!(!src.exists());
}

#[tokio::test]
async fn import_refuses_outside_staging() {
    let d = dirs();
    let app = app_with(&d, test_config(&d.data, "http://127.0.0.1:9"));
    std::fs::create_dir_all(d.data.join("db")).unwrap();
    let harness_db = d.data.join("db/harness.db");
    std::fs::write(&harness_db, "db").unwrap();
    let link = d.staging.join("att-link");
    std::os::unix::fs::symlink(&harness_db, &link).unwrap();
    std::fs::create_dir_all(d.staging.join("sub")).unwrap();
    let nested = d.staging.join("sub/att1");
    std::fs::write(&nested, "nested").unwrap();
    let dotted = d.staging.join("sub/../att2");
    std::fs::write(d.staging.join("att2"), "dotted").unwrap();
    for src in [&harness_db, &link, &nested, &dotted, &d.staging] {
        let res = app.import_attachment("attachments", FIRST, "x", src).await;
        assert!(matches!(res, Err(AppError::Invalid(_))), "{src:?}: {res:?}");
    }
    assert_eq!(std::fs::read(&harness_db).unwrap(), b"db");
    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(nested.exists() && d.staging.join("att2").exists());
    let inbox = d.data.join("vfs/inbox/attachments");
    assert!(!inbox.exists() || tree(&inbox).len() <= 1, "nothing moved");
}

/// Hostile images as attachments (Task 11b): a decompression bomb and a 3 KB progressive JPEG
/// of 99 scans claiming 50 MP are prepared or left out with a note, each within the converter's
/// deadline (they decode in its child process, never in the core), and the runtime is never
/// restarted.
#[tokio::test]
async fn hostile_images_bounded() {
    let d = dirs();
    let server = model(None).await;
    let mut cfg = test_config(&d.data, &server.origin());
    // The shipped deadline is 10 s; a shorter one bounds the same way.
    cfg.debug_prepare_timeout = Some(PREPARE_DEADLINE);
    let app = started_with(&d, cfg).await;
    let mut bomb = Vec::new();
    DynamicImage::ImageLuma8(image::GrayImage::new(7000, 7000))
        .write_to(&mut Cursor::new(&mut bomb), ImageFormat::Png)
        .unwrap();
    let mut prog = include_bytes!("fixtures/progressive-99-scans.jpg").to_vec();
    let sof = (0..prog.len() - 1)
        .find(|&i| prog[i] == 0xFF && prog[i + 1] == 0xC2)
        .unwrap();
    prog[sof + 5..sof + 7].copy_from_slice(&6250u16.to_be_bytes());
    prog[sof + 7..sof + 9].copy_from_slice(&8000u16.to_be_bytes());
    let mut paths = Vec::new();
    for (name, bytes) in [("bomb.png", &bomb), ("prog.jpg", &prog)] {
        let src = stage(&d, bytes);
        paths.push(
            app.import_attachment("attachments", FIRST, name, &src)
                .await
                .unwrap(),
        );
    }
    let started = std::time::Instant::now();
    within("submit", app.submit_text("look", paths.clone()))
        .await
        .unwrap();
    // Two images, each within the deadline plus a second, and the model's turn.
    let bound = 2 * (PREPARE_DEADLINE + Duration::from_secs(1));
    assert!(started.elapsed() < bound, "{:?}", started.elapsed());
    let blocks = last_user_content(&server, 0);
    let text = text_of(&blocks);
    for p in &paths {
        assert!(text.contains(p.as_str()), "{text}");
    }
    let restarted = app
        .with_agent(async |a| a.debug_runtime_restarted().await)
        .await
        .unwrap();
    assert!(!restarted);
}

/// The request budget of images the test checks (8 MiB, `runtime-js` image-budget).
const REQUEST_IMAGE_BUDGET: usize = 8 << 20;

/// Many large images over one conversation (Task 11b): six messages of two noisy photos each,
/// fitted to the 8 MiB per message (about 4.4 + 3.6 MiB of base64). The photos sent add up to
/// several times the request budget (asserted), so from the second message on the oldest images
/// must be left out. Stored images are references (`image-budget`), so the history stays small in
/// the runtime's heap: every message is answered, the runtime is never restarted, and every
/// request carries at most the 8 MiB request budget of images (plus its text), the oldest left
/// out with their paths. The turn count (it was 35, which also reproduced an old heap exhaustion
/// at turn 26 from images kept inline) was cut to what crosses the budget; the heap property is
/// pinned by what the requests show: bodies stay under the budget and old images are references.
#[tokio::test]
async fn many_large_images_keep_working() {
    let d = dirs();
    let turns = 6;
    let scripts: Vec<Vec<Step>> = (0..turns).map(|_| script(HELLO)).collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let app = started(&d, &server, false).await;
    let photo = noisy_png(1300, 1300);
    // The cap is really exceeded: the photos' bytes are several times the request budget.
    assert!(
        photo.len() * 2 * turns > 4 * REQUEST_IMAGE_BUDGET,
        "{} photo bytes do not cross the {REQUEST_IMAGE_BUDGET}-byte budget enough",
        photo.len() * 2 * turns
    );
    let mut first = None;
    for t in 0..turns {
        let mut paths = Vec::new();
        for k in 0..2 {
            let src = stage(&d, &photo);
            let name = format!("t{t}-{k}.png");
            paths.push(
                app.import_attachment("attachments", FIRST, &name, &src)
                    .await
                    .unwrap(),
            );
        }
        first.get_or_insert(paths[0].clone());
        within("submit", app.submit_text("look", paths))
            .await
            .unwrap_or_else(|e| panic!("turn {t}: {e:?}"));
    }
    let restarted = app
        .with_agent(async |a| a.debug_runtime_restarted().await)
        .await
        .unwrap();
    assert!(!restarted);
    let requests = server.requests();
    assert_eq!(requests.len(), turns);
    for (i, r) in requests.iter().enumerate() {
        assert!(
            r.body.len() < REQUEST_IMAGE_BUDGET + (1 << 20),
            "request {i}: {} bytes",
            r.body.len()
        );
        // From the second message on, the history's images are left out, not sent again.
        if i >= 1 {
            assert!(
                String::from_utf8_lossy(&r.body).contains("left out of this request"),
                "request {i} left nothing out"
            );
        }
    }
    // The budget binds: the last request still carries most of it in images.
    assert!(
        requests[turns - 1].body.len() > REQUEST_IMAGE_BUDGET / 2,
        "{} bytes",
        requests[turns - 1].body.len()
    );
    // The last request left the first message's images out, naming their files.
    let last = String::from_utf8_lossy(&requests[turns - 1].body).to_string();
    let first = first.unwrap();
    assert!(
        last.contains(&format!(
            "left out of this request to keep it within the size limits: {first}"
        )),
        "no placeholder for {first}"
    );
}

/// Task 0 (owner 2026-11-28; preflight P1): an attachment belongs to the conversation it was
/// imported for (`/inbox/attachments/<conversation>/<stamp>/<name>`); another conversation's
/// submission naming it is refused, and root takes none.
#[tokio::test]
async fn attachments_live_under_their_conversation() {
    let d = dirs();
    let server = model(None).await;
    let app = started(&d, &server, false).await;
    let a = within("new A", app.new_conversation(None)).await.unwrap();
    // Creating B opens it.
    within("new B", app.new_conversation(None)).await.unwrap();
    let src = stage(&d, b"notes");
    let path = app
        .import_attachment("attachments", &a, "notes.txt", &src)
        .await
        .unwrap();
    assert!(
        path.starts_with(&format!("/inbox/attachments/{a}/")),
        "{path}"
    );
    assert!(d.data.join("vfs").join(&path[1..]).is_file());
    // B is shown: A's file is refused, nothing is submitted.
    let res = within("submit in B", app.submit_text("hi", vec![path.clone()])).await;
    assert!(matches!(res, Err(AppError::Invalid(_))), "{res:?}");
    assert!(server.requests().is_empty());
    within("open A", app.open_conversation(&a)).await.unwrap();
    let out = within("submit in A", app.submit_text("hi", vec![path.clone()]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert!(text_of(&last_user_content(&server, 0)).contains(&path));
    // Root, and a malformed id, take no import.
    for bad in ["1", "x", "", "../2"] {
        let src = stage(&d, b"x");
        let res = app
            .import_attachment("attachments", bad, "n.txt", &src)
            .await;
        assert!(matches!(res, Err(AppError::Invalid(_))), "{bad:?}: {res:?}");
        assert!(!src.exists(), "{bad:?}: the refused copy is removed");
    }
}
