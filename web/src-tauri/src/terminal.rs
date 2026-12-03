//! Linux host services for terminal clipboard, font fallback and link activation.

use std::{process::Command, time::Duration};

async fn host_task<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|e| e.to_string())?
}

async fn clipboard_reply<T>(
    result: tokio::sync::oneshot::Receiver<Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(Duration::from_secs(5), result)
        .await
        .map_err(|_| "Clipboard request timed out".to_owned())?
        .map_err(|e| e.to_string())?
}

fn clipboard(selection: &str) -> Result<gtk::Clipboard, String> {
    use gtk::gdk::{SELECTION_CLIPBOARD, SELECTION_PRIMARY};
    let atom = match selection {
        "clipboard" => SELECTION_CLIPBOARD,
        "primary" => SELECTION_PRIMARY,
        _ => return Err("Unknown clipboard selection".into()),
    };
    Ok(gtk::Clipboard::get(&atom))
}

#[tauri::command]
pub async fn terminal_clipboard_read(
    app: tauri::AppHandle,
    selection: String,
) -> Result<Option<String>, String> {
    let (reply, result) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || match clipboard(&selection) {
        Ok(clipboard) => clipboard.request_text(move |_, text| {
            let _ = reply.send(Ok(text.map(str::to_owned)));
        }),
        Err(error) => {
            let _ = reply.send(Err(error));
        }
    })
    .map_err(|e| e.to_string())?;
    clipboard_reply(result).await
}

#[tauri::command]
pub async fn terminal_clipboard_write(
    app: tauri::AppHandle,
    selection: String,
    text: String,
) -> Result<(), String> {
    if text.contains('\0') {
        return Err("Clipboard text contains a NUL character".into());
    }
    let (reply, result) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let written = clipboard(&selection).map(|clipboard| clipboard.set_text(&text));
        let _ = reply.send(written);
    })
    .map_err(|e| e.to_string())?;
    clipboard_reply(result).await
}

#[tauri::command]
pub async fn terminal_clipboard_png(app: tauri::AppHandle) -> Result<tauri::ipc::Response, String> {
    let (reply, result) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || match clipboard("clipboard") {
        Ok(clipboard) => {
            clipboard.request_contents(&gtk::gdk::Atom::intern("image/png"), move |_, data| {
                let bytes = match data.length() {
                    ..=0 => Ok(Vec::new()),
                    n if n > 20 * 1024 * 1024 => Err("Clipboard PNG exceeds 20 MiB".into()),
                    _ => Ok(data.data()),
                };
                let _ = reply.send(bytes);
            })
        }
        Err(error) => {
            let _ = reply.send(Err(error));
        }
    })
    .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(clipboard_reply(result).await?))
}

#[tauri::command]
pub async fn terminal_font_fallbacks(family: String) -> Result<Vec<String>, String> {
    host_task(move || {
        let pattern = if family.is_empty() {
            "monospace"
        } else {
            &family
        };
        let output = Command::new("fc-match")
            .args(["-s", "--format", "%{family[0]}\n", "--", pattern])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!("fc-match exited with {}", output.status));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn terminal_open_url(href: String) -> Result<(), String> {
    let url = url::Url::parse(&href).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
        return Err("Unsupported terminal URL".into());
    }
    host_task(move || {
        let status = Command::new("xdg-open")
            .arg(url.as_str())
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("xdg-open exited with {status}"))
    })
    .await
}
