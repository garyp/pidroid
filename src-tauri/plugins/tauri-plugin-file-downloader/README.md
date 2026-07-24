# tauri-plugin-file-downloader

A generic background file downloader for Tauri 2.x mobile apps. Android-only
in v1 (desktop implementations return `UNSUPPORTED_PLATFORM`, except for the
platform-agnostic `sha256` and `get_downloads_root` operations).

This plugin is intentionally self-contained — it has no dependency on any
host application's code — so it can be extracted to its own repository
without changes.

## Layout

Standard Tauri v2 plugin layout:

- `src/lib.rs` — plugin definition (`init()`), command handlers, `FileDownloaderExt`.
- `src/models.rs` — serde wire types shared with `guest-js`.
- `src/desktop.rs` — desktop `FileDownloader` implementation.
- `src/mobile.rs` — mobile `FileDownloader` implementation, forwards to the
  Android plugin class (`app.pidroid.plugins.downloader.DownloaderPlugin`)
  via `run_mobile_plugin`.
- `src/sha256.rs` — local file SHA-256 hashing (used to verify downloads).
- `guest-js/index.ts` — TypeScript bindings (`@pidroid/plugin-file-downloader`
  in the host app's alias config).
- `permissions/default.toml` — default permission set (`file-downloader:default`).

## Commands

| Command | Description |
|---|---|
| `startDownload(opts, onEvent)` | Starts a background download, streaming `DownloadEvent`s. |
| `watchDownload(downloadId, onEvent)` | Re-attaches to an in-progress download's event stream. |
| `listDownloads()` | Lists all known downloads. |
| `cancelDownload(downloadId)` | Cancels an in-progress download. |
| `removeDownload(downloadId)` | Removes a download's record (and file, if present). |
| `sha256(absolutePath)` | Hashes a local file — platform-agnostic. |
| `getDownloadsRoot()` | Resolves the root directory downloads are written under. |

## Status

The Android side (`DownloaderPlugin.kt`) is not implemented yet — mobile
calls will fail until that lands. Desktop calls other than `sha256` and
`getDownloadsRoot` return `Err("UNSUPPORTED_PLATFORM: file-downloader is
Android-only in v1")` by design.
