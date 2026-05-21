/// `open_url` — open an arbitrary https:// URL in the system browser.
///
/// Unlike `oauth_open_url` (which is restricted to OAuth IdP flows), this
/// command is intended for extension-initiated "open in browser" actions.
///
/// ## Security invariant
///
/// Only `https://` URLs are accepted.  Any other scheme (http, file, pidroid,
/// data, javascript, …) is rejected with an error.  This prevents extensions
/// from using this command to open local files or execute script URIs.
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

/// Open `url` in the device's default browser.
///
/// Returns `Ok(())` on success, `Err(String)` on validation failure or if the
/// opener plugin itself reports an error.
#[tauri::command]
pub async fn open_url(app: AppHandle, url: String) -> Result<(), String> {
    let parsed = url::Url::parse(&url).map_err(|e| format!("open_url: invalid URL: {e}"))?;
    if parsed.scheme() != "https" {
        return Err(format!(
            "open_url: only https:// URLs are allowed, got '{}'",
            parsed.scheme()
        ));
    }
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| format!("open_url: opener failed: {e}"))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    /// Validate our URL-scheme check logic in isolation (no AppHandle needed).
    fn scheme_is_https(url: &str) -> bool {
        url::Url::parse(url)
            .ok()
            .map(|u| u.scheme() == "https")
            .unwrap_or(false)
    }

    #[test]
    fn accepts_https_url() {
        assert!(scheme_is_https("https://example.com/path?q=1"));
    }

    #[test]
    fn rejects_http_url() {
        assert!(!scheme_is_https("http://example.com"));
    }

    #[test]
    fn rejects_file_url() {
        assert!(!scheme_is_https("file:///etc/passwd"));
    }

    #[test]
    fn rejects_pidroid_scheme() {
        assert!(!scheme_is_https("pidroid://oauth-callback"));
    }

    #[test]
    fn rejects_javascript_scheme() {
        assert!(!scheme_is_https("javascript:alert(1)"));
    }

    #[test]
    fn rejects_invalid_url() {
        assert!(!scheme_is_https("not-a-url"));
    }
}
