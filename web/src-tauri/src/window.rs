//! Apply GTK idle inhibition for the desktop window, and open its inspector.

use std::sync::atomic::{AtomicU32, Ordering};

use gtk::prelude::*;
use tauri::Manager;

#[derive(Default)]
pub struct IdleInhibitor(AtomicU32);

#[tauri::command]
pub async fn window_inhibit_idle(
    window: tauri::WebviewWindow,
    enabled: bool,
) -> Result<(), String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let native = window.clone();
    window
        .run_on_main_thread(move || {
            let result = set_idle_inhibit(&native, enabled);
            drop(send.send(result));
        })
        .map_err(|error| error.to_string())?;
    receive.await.map_err(|error| error.to_string())?
}

fn set_idle_inhibit(window: &tauri::WebviewWindow, enabled: bool) -> Result<(), String> {
    let native = window.gtk_window().map_err(|error| error.to_string())?;
    let application = native.application().ok_or("No desktop application")?;
    let cookie = &window.state::<IdleInhibitor>().inner().0;
    let current = cookie.load(Ordering::Relaxed);
    if enabled && current == 0 {
        let next = application.inhibit(
            Some(&native),
            gtk::ApplicationInhibitFlags::IDLE,
            Some("SlopWorld is open"),
        );
        if next == 0 {
            return Err("The desktop did not grant idle inhibition.".into());
        }
        cookie.store(next, Ordering::Relaxed);
    } else if !enabled && current != 0 {
        application.uninhibit(current);
        cookie.store(0, Ordering::Relaxed);
    }
    Ok(())
}

/// WebKitGTK denies web notifications unless the embedder grants them. Answering a live
/// permission request is not enough: WebKit keeps that answer only for the life of its
/// web process, so after a restart the page would read `"default"` and drop every
/// notification. The shell grants them to its own page unconditionally, so it hands the
/// app's origin to WebKit as allowed now and whenever a new web process starts, and the
/// page sees `"granted"` from its first load. Other permission requests keep WebKit's
/// default.
pub fn allow_notifications(window: &tauri::WebviewWindow) {
    let origin = match window.url() {
        Ok(url) => url,
        Err(error) => {
            eprintln!("slopworld: system notifications unavailable: {error}");
            return;
        }
    };
    let granted = window.with_webview(move |webview| {
        use webkit2gtk::{
            NotificationPermissionRequest, PermissionRequestExt, SecurityOrigin, WebContextExt,
            WebViewExt,
        };
        let view = webview.inner();
        view.connect_permission_request(|_, request| {
            if request.is::<NotificationPermissionRequest>() {
                request.allow();
                true
            } else {
                false
            }
        });
        let Some(context) = view.context() else {
            eprintln!("slopworld: system notifications unavailable: no web context");
            return;
        };
        // The setup-time URL is the bundled page (or the dev server); say which origin was
        // allowed, since a wrong one would leave the page at "default" without a trace.
        let origin = origin.as_str().to_owned();
        eprintln!("slopworld: system notifications allowed for {origin}");
        let initialize = move |context: &webkit2gtk::WebContext| {
            let allowed = SecurityOrigin::for_uri(&origin);
            context.initialize_notification_permissions(&[&allowed], &[]);
        };
        initialize(&context);
        context.connect_initialize_notification_permissions(initialize);
    });
    if let Err(error) = granted {
        eprintln!("slopworld: system notifications unavailable: {error}");
    }
}

/// WebKit's inspector, for profiling the webview itself (the `devtools` feature).
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri commands take their arguments by value"
)]
pub fn window_open_devtools(window: tauri::WebviewWindow) {
    window.open_devtools();
}

/// This machine's name, as the daemon reports its own: the font picker shows one list
/// when the desktop app runs where its daemon does.
#[tauri::command]
pub fn window_hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

#[derive(serde::Serialize)]
pub struct InstalledFont {
    family: String,
    monospace: bool,
}

#[tauri::command]
pub async fn window_installed_fonts() -> Result<Vec<InstalledFont>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let output = std::process::Command::new("fc-list")
            .args(["--format", "%{family[0]}\t%{spacing}\n"])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let mut catalog = std::collections::BTreeMap::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Some((family, spacing)) = line.split_once('\t') else {
                continue;
            };
            if family.is_empty() {
                continue;
            }
            let monospace = spacing
                .split(',')
                .any(|value| matches!(value, "90" | "100" | "110"));
            *catalog.entry(family.to_owned()).or_insert(false) |= monospace;
        }
        Ok(catalog
            .into_iter()
            .map(|(family, monospace)| InstalledFont { family, monospace })
            .collect())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(serde::Serialize)]
pub struct BinaryLocation {
    name: String,
    path: String,
}

#[tauri::command]
pub fn window_find_binaries(names: Vec<String>) -> Result<Vec<BinaryLocation>, String> {
    use std::os::unix::fs::PermissionsExt;

    if names.len() > 64
        || names.iter().any(|name| {
            name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
        })
    {
        return Err("Invalid binary names".into());
    }

    let path = std::env::var_os("PATH").unwrap_or_default();
    let directories: Vec<_> = std::env::split_paths(&path).collect();
    Ok(names
        .into_iter()
        .map(|name| {
            let path = directories
                .iter()
                .map(|directory| directory.join(&name))
                .find(|candidate| {
                    candidate
                        .metadata()
                        .is_ok_and(|info| info.is_file() && info.permissions().mode() & 0o111 != 0)
                })
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
            BinaryLocation { name, path }
        })
        .collect())
}
