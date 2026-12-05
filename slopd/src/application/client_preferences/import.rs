//! Read the mod's current profile TOML and older XML by their persisted field IDs.

use std::io::Read;

use serde_json::{Map, Value, json};
use xml::reader::{EventReader, XmlEvent};

use super::{DOCUMENT_LIMIT, SaveError};
use crate::shared::application_paths::Mode;

type Layer = Map<String, Value>;

/// Configured project IDs by name. The mod keyed project choices by name; the
/// client keys its project filter by ID, so the import resolves names here.
pub(crate) type ProjectIds = std::collections::BTreeMap<String, String>;

#[derive(Debug)]
pub(crate) enum ImportError {
    Missing,
    Invalid,
    Save(SaveError),
}

pub(super) fn read(
    text: Option<&str>,
    projects: &ProjectIds,
) -> Result<(Layer, Layer), ImportError> {
    if let Some(text) = text {
        return convert(text, projects);
    }
    let directory = Mode::Native
        .profile_path_for(None)
        .map_err(|_no_profile| ImportError::Missing)?
        .join("Config");
    for filename in [
        "SlopWorld.toml",
        "Mod_SlopWorld_SlopWorld.xml",
        "SlopWorld.xml",
    ] {
        match std::fs::File::open(directory.join(filename)) {
            Ok(file) => {
                let mut text = String::new();
                file.take(DOCUMENT_LIMIT as u64 + 1)
                    .read_to_string(&mut text)
                    .map_err(|_unreadable| ImportError::Invalid)?;
                return convert(&text, projects);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(ImportError::Invalid),
        }
    }
    Err(ImportError::Missing)
}

fn convert(text: &str, projects: &ProjectIds) -> Result<(Layer, Layer), ImportError> {
    if text.len() > DOCUMENT_LIMIT {
        return Err(ImportError::Invalid);
    }
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let raw: Layer = if text.starts_with('<') {
        xml_fields(text)?
    } else {
        let table: toml::Table = toml::from_str(text).map_err(|_malformed| ImportError::Invalid)?;
        serde_json::to_value(table)
            .map_err(|_unrepresentable| ImportError::Invalid)?
            .as_object()
            .cloned()
            .ok_or(ImportError::Invalid)?
    };

    let shared = shared_layer(&raw);
    let device = device_layer(&raw, projects);
    if shared.is_empty() && device.is_empty() {
        return Err(ImportError::Invalid);
    }
    Ok((shared, device))
}

/// Per-device values: fonts, sizes, sidebar and statusbar choices.
fn device_layer(raw: &Layer, projects: &ProjectIds) -> Layer {
    let mut device = Layer::new();
    for (old, new) in [
        ("sidebarShowHidden", "sidebarHiddenFiles"),
        ("sidebarShowGitignored", "sidebarIgnoredFiles"),
        ("statusbarUsage", "statusbarUsage"),
        ("statusbarAgentIndicators", "agentIndicators"),
        ("statusbarJukebox", "statusbarJukebox"),
        ("statusbarPlanner", "statusbarBoard"),
        ("usageSpent", "usageSpent"),
        ("fullscreen", "fullscreen"),
        ("inhibitScreensaver", "inhibitScreensaver"),
        ("radioMute", "radioMute"),
        ("radioStopOnExit", "radioStopOnExit"),
        ("askOnExit", "askOnExit"),
        ("stopSessionsOnExit", "stopSessionsOnExit"),
    ] {
        if let Some(value) = boolean(raw, old) {
            device.insert(new.into(), json!(value));
        }
    }
    for (old, new) in [
        ("fontName", "terminalFont"),
        ("uiFontName", "uiFont"),
        ("timeZone", "timeZone"),
        ("radio", "radio"),
    ] {
        if let Some(value) = string(raw, old) {
            device.insert(new.into(), json!(value));
        }
    }
    if let Some(value) = string(raw, "radioOutput").and_then(|value| match value {
        "local" => Some("local"),
        "server" => Some("host"),
        _ => None,
    }) {
        device.insert("radioOutput".into(), json!(value));
    }
    if let Some(value) = number(raw, "fontSize") {
        device.insert("terminalSize".into(), json!(value.round().clamp(8.0, 40.0)));
    }
    if let Some(value) = number(raw, "uiFontSize") {
        device.insert("uiFontSize".into(), json!(value.round().clamp(0.0, 24.0)));
    }
    if let Some(value) = number(raw, "sidebarWidth") {
        device.insert("sidebarWidth".into(), json!(value.clamp(150.0, 460.0)));
    }
    if let Some(value) = number(raw, "radioVolume") {
        device.insert("radioVolume".into(), json!(value.clamp(0.0, 1.0)));
    }
    device_lists(raw, &mut device);
    device_layout(raw, &mut device);
    project_filter(raw, projects, &mut device);
    device
}

/// The mod's `sidebarFilter` (`SidebarProjectState`): empty shows every project,
/// `[none]` is the loose-session bucket and `[no projects]` an explicit empty
/// selection. The client's `sidebarProjects` holds IDs, `""` for loose sessions,
/// and leaves the key out for every project. A name with no configured project
/// matched no rows in the mod, so dropping it keeps what was shown.
fn project_filter(raw: &Layer, projects: &ProjectIds, device: &mut Layer) {
    let Some(filter) = string(raw, "sidebarFilter") else {
        return;
    };
    let mut lines = profile_lines(filter).peekable();
    if lines.peek().is_none() {
        return;
    }
    let mut ids: Vec<&str> = lines
        .filter_map(|name| match name {
            "[none]" => Some(""),
            "[no projects]" => None,
            name => projects.get(name).map(String::as_str),
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    device.insert("sidebarProjects".into(), json!(ids));
}

/// Per-device lists: hidden radio sources and usage icons.
fn device_lists(raw: &Layer, device: &mut Layer) {
    if let Some(value) = string(raw, "radioHiddenSources") {
        device.insert(
            "radioHiddenSources".into(),
            json!(profile_lines(value).collect::<Vec<_>>()),
        );
    }
    if let Some(value) = string(raw, "usageIcons") {
        let icons: Map<String, Value> = profile_lines(value)
            .filter_map(|line| line.split_once('='))
            .filter(|(key, id)| !key.is_empty() && !id.is_empty())
            .map(|(key, id)| (key.to_owned(), json!(id)))
            .collect();
        device.insert("usageIcons".into(), json!(icons));
    }
}

/// Per-device layout: folds, enum choices, agent filter, clock and workspace tab.
fn device_layout(raw: &Layer, device: &mut Layer) {
    if raw.contains_key("foldedProjects") || raw.contains_key("sidebarOpenFilesVisible") {
        let mut folds: Vec<_> = profile_lines(string(raw, "foldedProjects").unwrap_or_default())
            .map(|project| format!("project:{project}"))
            .collect();
        if boolean(raw, "sidebarOpenFilesVisible") == Some(false) {
            folds.push("section:open".into());
        }
        device.insert("sidebarFolds".into(), json!(folds));
    }
    for (key, choices) in [
        ("sidebarSide", &["left", "right"][..]),
        ("uiDensity", &["default", "compact"][..]),
        ("statusbarSummaryPosition", &["left", "center"][..]),
        ("statusbarClockPosition", &["right", "center", "hidden"][..]),
        ("timeFormat", &["24-hour", "12-hour"][..]),
        (
            "dateFormat",
            &["yyyy-MM-dd", "dd/MM/yyyy", "MM/dd/yyyy"][..],
        ),
    ] {
        if let Some(value) = string(raw, key).filter(|value| choices.contains(value)) {
            device.insert(key.into(), json!(value));
        }
    }
    // The web client parses the mod's own `AgentStatusSelection` string, Shells included.
    if let Some(filter) = string(raw, "sidebarAgentStatus").filter(|value| !value.trim().is_empty())
    {
        device.insert("sidebarAgentStatus".into(), json!(filter.trim()));
    }
    if string(raw, "statusbarClockPosition").is_some() {
        let clock = match (
            string(raw, "statusbarClockPosition"),
            string(raw, "timeFormat"),
        ) {
            (Some("center" | "right"), Some("12-hour")) => "12h",
            (Some("center" | "right"), _) => "24h",
            _ => "off",
        };
        device.insert("statusbarClock".into(), json!(clock));
    }
    if raw.contains_key("sidebarTab") || raw.contains_key("sidebarHidden") {
        let tab = string(raw, "sidebarTab")
            .filter(|value| {
                ["agents", "files", "git", "search", "tasks", "library"].contains(value)
            })
            .unwrap_or("agents");
        device.insert(
            "workspace".into(),
            json!({
                "sidebarTab": tab,
                "sidebarVisible": !boolean(raw, "sidebarHidden").unwrap_or(false)
            }),
        );
    }
}

/// Values shared by every client: themes and code display.
fn shared_layer(raw: &Layer) -> Layer {
    let mut shared = Layer::new();
    for (source, target) in [("uiScheme", "uiTheme"), ("theme", "terminalTheme")] {
        if let Some(id) = string(raw, source)
            .filter(|id| theme_id(id) || (source == "theme" && *id == "match-ui"))
        {
            shared.insert(target.into(), json!(id));
        }
    }
    if let Some(value) = string(raw, "cursorColor").filter(|value| {
        value.len() == 7
            && value.starts_with('#')
            && value.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
    }) {
        shared.insert("terminalCursorColor".into(), json!(value));
    }
    if let Some(value) = boolean(raw, "codeLineNumbers") {
        shared.insert("codeLineNumbers".into(), json!(value));
    }
    for (key, engine) in [
        ("codeHighlightTheme", "highlight"),
        ("codePygmentsTheme", "pygments"),
        ("codeBatTheme", "bat"),
    ] {
        if let Some(theme) = string(raw, key).filter(|value| !value.is_empty()) {
            shared.insert(format!("codeTheme/{engine}"), json!(theme));
        }
    }
    shared
}

fn theme_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    !matches!(id, "default" | "match-ui")
        && id.len() <= 64
        && bytes
            .next()
            .is_some_and(|ch| matches!(ch, b'a'..=b'z' | b'0'..=b'9'))
        && bytes.all(|ch| matches!(ch, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
}

fn profile_lines(value: &str) -> impl Iterator<Item = &str> {
    value.lines().map(str::trim).filter(|line| !line.is_empty())
}

fn string<'a>(fields: &'a Layer, key: &str) -> Option<&'a str> {
    fields.get(key)?.as_str()
}

fn boolean(fields: &Layer, key: &str) -> Option<bool> {
    fields
        .get(key)?
        .as_bool()
        .or_else(|| match string(fields, key)? {
            "True" | "true" => Some(true),
            "False" | "false" => Some(false),
            _ => None,
        })
}

fn number(fields: &Layer, key: &str) -> Option<f64> {
    fields
        .get(key)?
        .as_f64()
        .or_else(|| string(fields, key)?.parse().ok())
        .filter(|n| n.is_finite())
}

fn xml_fields(text: &str) -> Result<Layer, ImportError> {
    let mut fields = Layer::new();
    let mut depth = 0usize;
    let mut settings_depth = None;
    let mut field = None;
    let mut data = String::new();
    for event in EventReader::from_str(text) {
        match event.map_err(|_malformed| ImportError::Invalid)? {
            XmlEvent::StartElement { name, .. } => {
                depth += 1;
                if depth > 32 {
                    return Err(ImportError::Invalid);
                }
                if name.local_name == "settings"
                    || (settings_depth.is_none() && name.local_name == "ModSettings")
                {
                    settings_depth = Some(depth);
                } else if settings_depth == Some(depth - 1) {
                    field = Some(name.local_name);
                    data.clear();
                }
            }
            XmlEvent::Characters(chars) | XmlEvent::CData(chars)
                if settings_depth == depth.checked_sub(1) =>
            {
                data.push_str(&chars);
                if data.len() > DOCUMENT_LIMIT {
                    return Err(ImportError::Invalid);
                }
            }
            XmlEvent::EndElement { .. } => {
                if settings_depth == depth.checked_sub(1)
                    && let Some(key) = field.take()
                {
                    fields.insert(key, json!(data.trim()));
                }
                if settings_depth == Some(depth) {
                    settings_depth = None;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    Ok(fields)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
