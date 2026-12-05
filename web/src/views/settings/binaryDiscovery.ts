//! The PATH inventory, by the environment that uses each executable.

export const binaryInventory = [
  { group: "SlopWorld", name: "slopd", use: "daemon service", environment: "desktop" },
  { group: "SlopWorld", name: "slopctl", use: "agent coordination CLI", environment: "desktop" },
  { group: "SlopWorld", name: "slopcar", use: "Linux sidecar launcher", environment: "desktop" },
  { group: "Runtime", name: "tmux", use: "session multiplexer", environment: "daemon" },
  { group: "Runtime", name: "bwrap", use: "sandbox isolation", environment: "daemon" },
  { group: "Runtime", name: "pasta", use: "private networking", environment: "daemon" },
  { group: "Runtime", name: "systemctl", use: "user service control", environment: "desktop" },
  { group: "Runtime", name: "systemd-run", use: "per-agent scopes", environment: "daemon" },
  { group: "Runtime", name: "ps", use: "sandbox process inspection", environment: "daemon" },
  { group: "Runtime", name: "rg", use: "workspace search", environment: "daemon" },
  { group: "Runtime", name: "git", use: "Git view and snapshots", environment: "daemon" },
  { group: "Runtime", name: "env", use: "pager environment", environment: "daemon" },
  { group: "Runtime", name: "bash", use: "default shell", environment: "daemon" },
  { group: "Runtime", name: "zsh", use: "alternate shell", environment: "daemon" },
  { group: "Runtime", name: "fish", use: "alternate shell", environment: "daemon" },
  { group: "Runtime", name: "nu", use: "alternate shell", environment: "daemon" },
  { group: "Runtime", name: "pwsh", use: "alternate shell", environment: "daemon" },
  { group: "Runtime", name: "sh", use: "POSIX shell", environment: "daemon" },
  { group: "Runtime", name: "tail", use: "slopctl log following", environment: "desktop" },
  { group: "Runtime", name: "journalctl", use: "slopctl daemon logs", environment: "desktop" },
  { group: "Agent CLIs", name: "claude", use: "Anthropic agent", environment: "daemon" },
  { group: "Agent CLIs", name: "codex", use: "OpenAI agent", environment: "daemon" },
  { group: "Agent CLIs", name: "opencode", use: "OpenCode agent", environment: "daemon" },
  { group: "Agent CLIs", name: "pi", use: "Pi agent", environment: "daemon" },
  { group: "Command tools", name: "less", use: "default pager", environment: "daemon" },
  { group: "Command tools", name: "moor", use: "optional pager", environment: "daemon" },
  { group: "Command tools", name: "delta", use: "Git diff pager", environment: "daemon" },
  { group: "Command tools", name: "more", use: "alternate pager", environment: "daemon" },
  { group: "Command tools", name: "bat", use: "pager/highlighter", environment: "daemon" },
  { group: "Command tools", name: "batcat", use: "bat on Debian", environment: "daemon" },
  { group: "Command tools", name: "highlight", use: "syntax highlighter", environment: "daemon" },
  { group: "Command tools", name: "pygmentize", use: "syntax highlighter", environment: "daemon" },
  { group: "Command tools", name: "micro", use: "default editor", environment: "daemon" },
  { group: "Command tools", name: "vim", use: "alternate editor", environment: "daemon" },
  { group: "Command tools", name: "nvim", use: "Neovim editor", environment: "daemon" },
  { group: "Command tools", name: "nano", use: "alternate editor", environment: "daemon" },
  { group: "Command tools", name: "emacsclient", use: "Emacs editor", environment: "daemon" },
  { group: "Desktop, audio, and clipboard", name: "gio", use: "open host applications", environment: "daemon" },
  { group: "Desktop, audio, and clipboard", name: "gdbus", use: "native application chooser", environment: "daemon" },
  { group: "Desktop, audio, and clipboard", name: "wl-copy", use: "Wayland clipboard writes", environment: "desktop" },
  { group: "Desktop, audio, and clipboard", name: "wl-paste", use: "Wayland clipboard reads", environment: "desktop" },
  { group: "Desktop, audio, and clipboard", name: "pactl", use: "audio device lookup", environment: "desktop" },
  { group: "Desktop, audio, and clipboard", name: "songrec", use: "jukebox recognition", environment: "desktop" },
  { group: "Desktop, audio, and clipboard", name: "ncspot", use: "Spotify playback", environment: "daemon" },
] as const;

export type BinarySpec = (typeof binaryInventory)[number];

export function binaryPaths(entries: readonly { name: string; path: string }[]): Map<string, string> {
  return new Map(entries.map(({ name, path }) => [name.toLowerCase(), path]));
}
