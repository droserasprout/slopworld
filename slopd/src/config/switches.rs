//! Sandbox switches: the plain-language access an agent is allowed, on top of fixed protections.
//!
//! Every switch means "allow" and is off unless settings turn it on. A switch maps onto the
//! preset mechanism: when off it applies its `off` presets (usually a hide list), when on its
//! `on` presets (usually a socket or a re-exposed credential). The fixed part stays in `global`.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchGroup {
    /// Any one of these reaches the host directly: an agent can run commands outside the
    /// sandbox on purpose. The other protections still apply inside it.
    Host,
    /// Credentials for accounts outside this computer.
    Accounts,
    /// Devices and files on this computer.
    Computer,
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Switch {
    pub id: &'static str,
    pub group: SwitchGroup,
    pub label: &'static str,
    /// What turning it on allows, in one line.
    pub allows: &'static str,
    #[serde(skip)]
    pub off: &'static [&'static str],
    #[serde(skip)]
    pub on: &'static [&'static str],
}

pub const SWITCHES: &[Switch] = &[
    Switch {
        id: "ssh",
        group: SwitchGroup::Host,
        label: "SSH",
        allows: "Your SSH agent, config and known hosts; keys stay hidden. Logs in wherever the agent's keys are trusted, this computer included.",
        // `global` hides the keys; `ssh` only shows what ssh needs through it.
        off: &[],
        on: &["ssh"],
    },
    Switch {
        id: "containers",
        group: SwitchGroup::Host,
        label: "Containers",
        allows: "Docker, Podman and registry logins. Containers start outside the sandbox; Docker's run as root.",
        off: &[],
        on: &["containers"],
    },
    Switch {
        id: "desktop",
        group: SwitchGroup::Host,
        label: "Desktop services",
        allows: "The session bus and systemd --user. Both start programs on the host.",
        off: &[],
        on: &["desktop"],
    },
    Switch {
        id: "x11",
        group: SwitchGroup::Host,
        label: "X11 display",
        allows: "Open windows on X11. X11 also lets it read other windows and type into them.",
        off: &[],
        on: &["x11"],
    },
    Switch {
        id: CONTROL,
        group: SwitchGroup::Host,
        label: "SlopWorld control",
        allows: "Run SlopWorld as you do: every agent, project and setting, and commands on the host. Applies at once. Workers never get it.",
        off: &[],
        // A role of the agent's own token, not access inside the sandbox: `Config::controls`.
        on: &[],
    },
    Switch {
        id: "gpg",
        group: SwitchGroup::Accounts,
        label: "GPG",
        allows: "Your GnuPG agent and public keyring: signing and decryption. Private keys stay hidden.",
        off: &[],
        on: &["gpg"],
    },
    Switch {
        id: "forges",
        group: SwitchGroup::Accounts,
        label: "GitHub and GitLab",
        allows: "The gh and glab logins and tokens: push, open pull requests, change repository settings.",
        off: &["hide-forges"],
        on: &["forges"],
    },
    Switch {
        id: "cloud",
        group: SwitchGroup::Accounts,
        label: "Cloud",
        allows: "AWS, Azure, Google Cloud, Kubernetes, DigitalOcean and Hetzner credentials.",
        off: &["hide-cloud"],
        on: &["cloud"],
    },
    Switch {
        id: "secrets",
        group: SwitchGroup::Accounts,
        label: "Secrets and tokens",
        allows: "Password stores, keyrings, .netrc, package registry tokens, shell histories, *_TOKEN, *_KEY and similar variables.",
        off: &["hide-secrets"],
        on: &[],
    },
    Switch {
        id: "browsers",
        group: SwitchGroup::Accounts,
        label: "Browser profiles",
        allows: "Browser and mail profiles: cookies, saved passwords, logged-in sessions.",
        off: &["hide-browsers"],
        on: &[],
    },
    Switch {
        id: "wayland",
        group: SwitchGroup::Computer,
        label: "Wayland display",
        allows: "Open windows on the Wayland desktop.",
        off: &[],
        on: &["wayland"],
    },
    Switch {
        id: "audio",
        group: SwitchGroup::Computer,
        label: "Audio",
        allows: "Play sound, and record from the microphone where PipeWire allows it.",
        off: &[],
        on: &["audio"],
    },
    Switch {
        id: "devices",
        group: SwitchGroup::Computer,
        label: "Devices",
        allows: "GPU, USB devices (phones, security keys, debug probes) and KVM for emulators.",
        off: &[],
        on: &["devices"],
    },
    Switch {
        id: "startup",
        group: SwitchGroup::Computer,
        label: "Startup files",
        allows: "Change what runs when you log in or open a shell: shell rc files, autostart, user units, git config.",
        off: &["protect-startup"],
        on: &[],
    },
];

/// The switch that gives an agent's own token administrative authority.
pub(crate) const CONTROL: &str = "slopworld";

/// Whether a switch is on: the agent's own choice, else the global one, else off.
pub fn allowed(id: &str, global: &BTreeMap<String, bool>, agent: &BTreeMap<String, bool>) -> bool {
    agent
        .get(id)
        .or_else(|| global.get(id))
        .copied()
        .unwrap_or(false)
}

/// The presets the switches add: every `off` preset of a switch that is off, then every
/// `on` preset of one that is on, so an allowed path wins over another switch's hide list.
pub fn switch_presets(
    global: &BTreeMap<String, bool>,
    agent: &BTreeMap<String, bool>,
) -> Vec<&'static str> {
    let (on, off): (Vec<&Switch>, Vec<&Switch>) = SWITCHES
        .iter()
        .partition(|switch| allowed(switch.id, global, agent));
    off.iter()
        .flat_map(|switch| switch.off)
        .chain(on.iter().flat_map(|switch| switch.on))
        .copied()
        .collect()
}

/// Presets only switches may apply: every `off` and `on` preset and what they require.
/// App and agent preset lists cannot name them, so a preset never grants what a switch denies.
pub fn switch_owned(table: &crate::presets::Table) -> std::collections::BTreeSet<String> {
    let mut owned = std::collections::BTreeSet::new();
    let mut pending: Vec<String> = SWITCHES
        .iter()
        .flat_map(|switch| switch.off.iter().chain(switch.on))
        .map(|name| (*name).to_string())
        .collect();
    while let Some(name) = pending.pop() {
        // A visited name is skipped, so a `requires` cycle cannot spin this loop.
        if !owned.insert(name.clone()) {
            continue;
        }
        if let Some(preset) = table.sandbox(&name) {
            pending.extend(preset.requires.iter().cloned());
        }
    }
    owned
}

/// The switch an id names, if any.
pub fn switch(id: &str) -> Option<&'static Switch> {
    SWITCHES.iter().find(|switch| switch.id == id)
}

#[cfg(test)]
#[path = "switches_tests.rs"]
mod tests;
