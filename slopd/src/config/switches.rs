//! Sandbox switches: the plain-language access an agent is allowed, on top of fixed protections.
//!
//! Every switch means "allow" and is off unless settings turn it on. A switch maps onto the
//! preset mechanism: when off it applies its `off` presets (usually a hide list), when on its
//! `on` presets (usually a socket or a re-exposed credential). The fixed part stays in `global`.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchGroup {
    /// Any one of these reaches the host directly; the other protections stop mattering.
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
        allows: "Your SSH keys and agent. Reaches every machine they open, this one included.",
        off: &["hide-ssh"],
        on: &["ssh-agent"],
    },
    Switch {
        id: "containers",
        group: SwitchGroup::Host,
        label: "Containers",
        allows: "Docker and Podman. Containers start outside the sandbox; Docker's run as root.",
        off: &[],
        on: &["docker", "podman"],
    },
    Switch {
        id: "desktop",
        group: SwitchGroup::Host,
        label: "Desktop services",
        allows: "The session bus and systemd --user. Both start programs on the host.",
        off: &[],
        on: &["systemd"],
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
        id: "slopworld",
        group: SwitchGroup::Host,
        label: "SlopWorld control",
        allows: "The daemon's root credential and its tmux server: every agent and host shell.",
        off: &[],
        on: &["slopworld-control"],
    },
    Switch {
        id: "gpg",
        group: SwitchGroup::Accounts,
        label: "GPG",
        allows: "Your GnuPG keys and agent: signing and decryption.",
        off: &["hide-gpg"],
        on: &["gpg-agent"],
    },
    Switch {
        id: "forges",
        group: SwitchGroup::Accounts,
        label: "GitHub and GitLab",
        allows: "The gh and glab logins: push, open pull requests, change repository settings.",
        off: &["hide-dev-tokens"],
        on: &["gh"],
    },
    Switch {
        id: "cloud",
        group: SwitchGroup::Accounts,
        label: "Cloud",
        allows: "AWS, Google Cloud, Azure and Kubernetes credentials.",
        off: &["hide-cloud"],
        on: &["aws", "kube"],
    },
    Switch {
        id: "secrets",
        group: SwitchGroup::Accounts,
        label: "Secrets and tokens",
        allows: "Password stores, keyrings, .netrc, package registry tokens, *_TOKEN and *_API_KEY variables.",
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
        id: "gpu",
        group: SwitchGroup::Computer,
        label: "GPU",
        allows: "Graphics and compute devices.",
        off: &[],
        on: &["gpu"],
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

/// Whether a switch is on: the agent's own choice, else the global one, else off.
pub fn allowed(id: &str, global: &BTreeMap<String, bool>, agent: &BTreeMap<String, bool>) -> bool {
    agent
        .get(id)
        .or_else(|| global.get(id))
        .copied()
        .unwrap_or(false)
}

/// The presets the switches add, in table order: `off` for a switch that is off, `on` otherwise.
pub fn switch_presets(
    global: &BTreeMap<String, bool>,
    agent: &BTreeMap<String, bool>,
) -> Vec<&'static str> {
    SWITCHES
        .iter()
        .flat_map(|switch| {
            if allowed(switch.id, global, agent) {
                switch.on
            } else {
                switch.off
            }
        })
        .copied()
        .collect()
}

/// The switch an id names, if any.
pub fn switch(id: &str) -> Option<&'static Switch> {
    SWITCHES.iter().find(|switch| switch.id == id)
}

#[cfg(test)]
#[path = "switches_tests.rs"]
mod tests;
