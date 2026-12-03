//! SlopWorld desktop shell: a Tauri window around the Solid workspace.
//!
//! The webview never sees daemon credentials. `daemon` owns the endpoint descriptor,
//! HTTP forwarding and the daemon socket; the frontend's `TauriTransport` is its only client.

mod daemon;
mod terminal;

pub fn run() {
    tauri::Builder::default()
        .manage(daemon::Bridge::default())
        .invoke_handler(tauri::generate_handler![
            daemon::daemon_http,
            daemon::daemon_connect,
            daemon::daemon_send,
            daemon::daemon_close,
            terminal::terminal_clipboard_read,
            terminal::terminal_clipboard_write,
            terminal::terminal_clipboard_png,
            terminal::terminal_font_fallbacks,
            terminal::terminal_open_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the SlopWorld shell");
}
