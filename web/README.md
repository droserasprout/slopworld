# SlopWorld web client

The SlopWorld client: Solid 2 and TypeScript in a Tauri 2 shell, also served to
plain browsers.

## Ownership

| Path                                                                        | Owns                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `src/protocol/`                                                             | `gen/` is generated: `slopworld_pb.ts` from `shared/slopworld.proto`, `routes.ts` from `shared/protocol.yaml` (`just client-generate`). `rpc.ts` is the typed `call()`; `wire.ts` frames socket messages.                                                                                                                                                                                                                                                                                                                |
| `src/transport/`                                                            | Byte transports. The browser uses same-origin HTTP and WebSocket with a daemon session cookie or the trusted Vite proxy. Tauri uses IPC with credentials held in Rust. A browser the daemon stops admitting pairs again in place (`pairing.ts`, prompt in `src/ui/pairing/`); the page never navigates away.                                                                                                                                                                                                             |
| `src/pairing/`                                                              | Standalone browser pairing page served by slopd. Use `slopctl web pair` to mint a code, `slopctl web list` to list sessions, and `slopctl web revoke ID` to disconnect one.                                                                                                                                                                                                                                                                                                                                              |
| `../slopd/src/api/web_bundle.rs`                                            | Browser bundle delivery. `SLOPD_WEB_DIR` selects a served directory. Debug builds default to `dist`. Release builds embed `SLOPWORLD_DIST`, else `dist` when built; packaging uses a fresh `just client-bundle`. Set `SLOPD_WEB_URL` to the public HTTPS URL when serving behind a reverse proxy; it may include a path, since the client resolves every daemon route relative to its page, but the origin must serve nothing else (see the proxy-path trap in `notes/protocol-wire.md`).                                |
| `../slopd/src/fonts/`                                                       | Authenticated `/api/fonts` discovery, ordered fallback coverage, and immutable OpenType objects cached by content hash.                                                                                                                                                                                                                                                                                                                                                                                                  |
| `../slopd/src/application/client_preferences.rs`                            | Shared preferences and per-device overlays. `GET /api/client/preferences/{device}` returns both layers and their revision. PUT replaces each supplied JSON object at the expected revision. `clientPreferencesChanged` tells clients to refetch.                                                                                                                                                                                                                                                                         |
| `src/app/services/preferences.ts`, `src/views/settings/`                    | Preference synchronization, Settings pages and isolated daemon configuration drafts.                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `src/ui/themes/`                                                            | Built-in and imported version-one UI and terminal themes, shell tokens, and the system color-mode adapter.                                                                                                                                                                                                                                                                                                                                                                                                               |
| `src/hub/`                                                                  | Framework-free connection coordinator. `hub.ts` owns generations, reconnect, the session list (`hub.sessions`), socket events (`hub.on(kind)`), typed calls (`hub.call(route, method, {params, query, body})`) and terminal feeds. `resource.ts` is the reusable stale-safe daemon value.                                                                                                                                                                                                                                |
| `src/app/`                                                                  | Long-lived owners: `context.ts` (`useApp()`, `currentApp()`), `services.ts` (one service per daemon area), `commands.ts` (workspace commands).                                                                                                                                                                                                                                                                                                                                                                           |
| `src/app/services/{sessions,catalog,tasks,usage}.ts`                        | Session and trash operations, authoritative launch and rename handoffs, template and preset reads, the task mailbox, and provider usage. The hub owns the session list, applied whole from each push; a handoff waits for the first list after its request. Usage pushes apply whole. The task mailbox polls while a feed or conversation is shown, sending its revision so an unchanged list is not resent; views read a task whole only when its row's `updatedMs` moves, sharing one read.                            |
| `src/app/services/projects.ts`, `src/views/projects/`                       | Accepted project/worktree catalog, project and mount edits, and sidebar project visibility. The device overlay stores visible project IDs, including a separate choice for loose sessions and temporary Library projects. Temporary projects keep their named tree headings. Files, Git and Search show every ready checkout of those projects.                                                                                                                                                                          |
| `src/app/services/files.ts`, `src/sidebar/files/`, `src/views/files/`       | Lazy checkout listings, vendored file icons, file mutations, and Library file actions.                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `src/app/services/fileFinder.ts`                                            | The palette's file lookup by name: one request per selected checkout, merged by score, for the latest text only.                                                                                                                                                                                                                                                                                                                                                                                                         |
| `src/app/services/search.ts`, `src/sidebar/search/`                         | Search drafts, submitted queries, and results grouped by checkout.                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `src/app/services/git.ts`, `src/sidebar/git/`, `src/views/git/`             | Git status and mutations for the shared checkout selection, with a bounded unified diff and a terminal for the full patch.                                                                                                                                                                                                                                                                                                                                                                                               |
| `src/app/services/jukebox.ts`, `src/views/jukebox/`                         | Station catalog and presets, daemon player controls, and per-client output, volume, and notice preferences. Browser radio uses the same-origin media relay.                                                                                                                                                                                                                                                                                                                                                              |
| `src/app/services/boards.ts`, `src/views/board/`                            | Board snapshots, updates, and archives. Shown boards poll while the page is shown, sending the held revision (`?since=`); a task reader polls only its linked cards (`?task=`). Links use card IDs and open the shared task conversation. A card's right-click menu (`cardMenu.ts`) and the card window share their actions in `cardActions.ts`.                                                                                                                                                                         |
| `src/app/services/library.ts`, `src/sidebar/library/`, `src/views/library/` | Saved prompts, shell commands, file actions, and timers. The daemon owns errand launches, schedule previews, and timer execution.                                                                                                                                                                                                                                                                                                                                                                                        |
| `src/views/readers/`, `src/views/markdown/`                                 | Scoped source, image, and Markdown panes, line navigation, and terminal file links. `targets.ts` owns preview slots: one unpinned preview per collection (Files and Git share one, Search has its own), pinned with `pinned=1`. `readerStatus.ts` names a reader's file, action and checkout for its Open row and the top bar.                                                                                                                                                                                           |
| `src/ui/WorkspaceView.tsx`, `src/workspace/drag.ts`                         | Splits and pane groups, with no tab strips or pane headers: the tree lists every pane (terminals as session rows, others in the Open section, except Settings and Board) and the top bar names the focused one. Drop a tree row on a group to stack it or near an edge to split. The focused group in a split gets an accent edge.                                                                                                                                                                                       |
| `src/workspace/`                                                            | Pure layout tree (`layout.ts`), workspace store (`workspace.ts`: panes, active tabs and focus cached in this browser only; sidebar state in the device overlay), command and keybinding registry (`commands.ts`).                                                                                                                                                                                                                                                                                                        |
| `src/views/`                                                                | Pane content. Each view is a `ViewDefinition` registered in `views/index.ts`; props are strings persisted with the layout.                                                                                                                                                                                                                                                                                                                                                                                               |
| `src/sidebar/`, `src/ui/Sidebar.tsx`                                        | The sidebar column: the always-on workspace tree (`agents/AgentsTree.tsx`, F1 focuses it) above a draggable divider and the tab pane. The row of tab buttons stays at the bottom, below an open page, and shows tabs registered in `sidebar/index.ts` (Files F2, Git F3, Search F4, Tasks F5, Library F6; a key that shows a tab focuses it). `browse/keyboardRows.ts` makes every tab's rows keyboard-operable by replaying the row's own click, double-click and menu. Toggle Sidebar in the palette hides the column. |
| `src/sidebar/tree/`                                                         | Sidebar node model. `nodes.ts` types projects, sessions and open views; `policy.ts` is the default grouping and order plus the Open section of non-terminal panes (pure, tested); `folds.ts` keeps folds by node id and the tree/tab split in the device layer; `model.ts` (`app.sidebar`) binds them to live catalogs and owns Alt+Z/X, Alt+A/S and Alt+1..0 navigation. Renderers never group or sort.                                                                                                                 |
| `src/sidebar/{agents,tasks}/`, `src/views/agents/`                          | Session actions, launch dialogs, task feed and task conversations. Project and worktree choices come from the shared project catalog. `views/agents/sessionActions.tsx` owns the sidebar menu and the session gizmos behind the stopped-pane grid and T/S/R/E/D/L/Delete keys. The Agent palette builds pickers from the same eligibility rules. The device layer stores status in `sidebarAgentStatus` and project folds in `foldedProjects`.                                                                           |
| `src/app/creation.ts`                                                       | The creation tree behind the sidebar + menu and the palette's Add… levels. Preset actions open a new draft in the appropriate Settings page.                                                                                                                                                                                                                                                                                                                                                                             |
| `src/terminal/`                                                             | Row parsing, live deltas, cell selection, link recognition and path request hooks, input mapping, Canvas2D damage, and daemon-correlated input latency.                                                                                                                                                                                                                                                                                                                                                                  |
| `src/views/terminal/`, `src/hub/terminal.ts`                                | Pane focus, drawing, pointer selection and text input. A touch opens the soft keyboard. A pane closes when the daemon drops its session (`endedSessions.ts`). The session feed owns the current frame, pinned scrollback, resize deferral, and socket input.                                                                                                                                                                                                                                                             |
| `src/platform/{clipboard,fonts}.ts`                                         | Clipboard and PRIMARY selection by host, terminal font preferences, browser FontFace registration, local desktop fallback lookup, and device-scale changes.                                                                                                                                                                                                                                                                                                                                                              |
| `src/platform/audio.ts`                                                     | Browser radio decoder and ICY title polling. Each attempt owns its listener, polling, and release.                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `src/platform/{contextMenu,touchMenu}.ts`                                   | Right-click and touch long-press menus: the browser's own menu stays only on text fields and links; a held touch in the sidebar or top bar dispatches `contextmenu` (iOS has none) and swallows that press's click and drag.                                                                                                                                                                                                                                                                                             |
| `src/ui/`                                                                   | Shell (`App.tsx`, `WorkspaceView.tsx`, `CommandPalette.tsx`), `kit/` primitives (buttons, fields, menus, dialogs, `confirmAction`), `reactive.ts` (`useValue`), `theme.css` tokens, `styles.css`.                                                                                                                                                                                                                                                                                                                        |
| `src/ui/statusbar/`                                                         | Provider windows and reset countdowns, plus jukebox playback controls and track notices. Each reset uses its provider's last successful poll.                                                                                                                                                                                                                                                                                                                                                                            |
| `src-tauri/`                                                                | Desktop shell with credential-backed HTTP and socket relay, native GTK clipboard and PRIMARY access, Fontconfig fallback lookup, and desktop URL opening.                                                                                                                                                                                                                                                                                                                                                                |
| `../tools/release/client.py`                                                | Debian 13 desktop packaging. `just client-package` builds deb, rpm, and Arch packages from one native build.                                                                                                                                                                                                                                                                                                                                                                                                             |
| `e2e/`                                                                      | Playwright smoke tests and the isolated slopd, tmux, and Vite fixture.                                                                                                                                                                                                                                                                                                                                                                                                                                                   |

## Client rules

- **Stale replies never publish.** Async work captures the hub generation and its
  own request revision, and rechecks both before writing state. Use `Resource`
  for daemon values; it already does this.
- **Pushes invalidate, HTTP is authoritative.** List push kinds in
  `refreshOn`; use `applyPush` only when the push carries the full value.
  A refresh during a read in flight joins one trailing read, so a burst of pushes
  costs at most two reads. A read a `publish` superseded is never joined, so a
  service that aborts its own read (Search) publishes first so a new run can start
  at once. Search only runs while its tab is shown. Closing it stops an active
  run, and checkout or connection changes while closed are picked up on reopen.
- **Services own state, views present it.** A view never calls a route for state
  that a service owns; mutations go through the service, which republishes.
- **Persist stable IDs,** never labels or positions (views, tabs, themes, commands).
- **Default chords stay out of the terminal's way:** F-keys, `Alt+…`, `Alt+Shift+…`
  and Ctrl+backquote; `tests/default-chords.test.ts` enforces this. Everything
  unbound reaches the focused terminal. The only plain keys are `?` (disabled while a
  text field or terminal has focus) and the session keys, which only the focused
  Agents tree or a stopped pane handles.

## Writing code

- Solid 2 is not Solid 1 or React. Read `node_modules/solid-js/CHEATSHEET.md` first.
  Traps: two-argument `createEffect(compute, apply)`; no signal writes in component
  bodies; `onSettled` for setup/teardown; don't destructure props; `<For>` items are
  plain values by default and accessors with `keyed={fn}` or `keyed={false}`;
  `JSX` types come from `@solidjs/web`. Read signals in an effect's compute, not its
  apply (`untrack` only for a deliberate one-time snapshot); pass dialog props as
  attributes, since a spread (`{...{ a, b }}`) makes every prop a reactive read. The
  e2e fixture fails a test on any `STRICT_READ_UNTRACKED` warning.
- Style only with `theme.css` tokens. Put feature CSS in a `.css` file next to the
  feature, imported by it.
- Shared registries (`views/index.ts`, `sidebar/index.ts`, `app/services.ts`,
  `styles.css`) are edited by several people. Make small, targeted edits; never
  rewrite them wholesale.
- Tests go in `tests/` (Vitest, node environment). Cover stale replies,
  reconnects and failure paths, not just the happy path.

## Run

```sh
just client-install
just client-test       # unit tests
just client-lint       # typecheck, Biome, ESLint promise and switch checks, Knip dead code
just client-format     # Biome format and safe lint fixes
just client-dev        # browser mode; Vite proxies /api and /ws with the token
just client-tauri      # desktop shell (needs webkit2gtk-4.1)
just desktop-lint desktop-test  # shell's Rustfmt, Clippy and tests (needs web/dist)
```

`client-dev` reads `$SLOPWORLD_ENDPOINT`, else
`~/.config/slopworld/endpoints/local.toml`.

The proxy adds that endpoint's root token to every `/api`, `/media` and `/ws`
request. CORS is off, and the proxy applies the daemon's cookie rule: it refuses
cross-origin requests and anything but the client's own fetches, `<audio>` and font
loads. Vite's host check and connect middleware never see WebSocket upgrades, so the
`/ws` proxy's `bypass` (`refuseUpgrade`) repeats both: the Host must be loopback, an IP
address or listed in `SLOPWORLD_ALLOWED_HOSTS`, and a browser's Origin must match it.
Without that, a DNS-rebound page would get a root socket. The proxy then strips the
Origin, since the daemon trusts a token socket's Origin only from loopback or
`SLOPD_WEB_URL`. Non-browser clients send none of those headers, so anything that reaches the
port gets root: host-network agents on loopback, sandboxes and tailnet peers on any
other bind or a `tailscale serve` front. Serve it only on loopback, and point it at a
demo daemon when you share it.

### Browser and desktop smoke checks

Run `just client-e2e` with the daemon build dependencies and tmux installed.
The suite builds slopd incrementally and serves Vite on loopback for the whole run.
Each spec file runs in its own Playwright project and worker, with its own daemon,
data root, private tmux server, fixture checkout and two shells; the run's Vite proxy
reaches that daemon by the port the page was opened on, so results never depend on file
order and four files run at once (`--workers` overrides). Set
`SLOPWORLD_E2E_SLOPD` to the absolute path of an existing, compatible daemon
binary to skip the build.

Set `SLOPWORLD_E2E_PREVIEW=1` to build the client and serve it with `vite preview`
instead. Time anything against that: Solid's development build instruments every
computation, and a 2,000-row Git tree takes about 4.6 s to draw there against 0.4 s
in production.

For a compatible system Chromium, set
`SLOPWORLD_E2E_CHROMIUM=/usr/bin/chromium` when running the suite. Otherwise,
`just client-e2e-browser` downloads Playwright's pinned headless Chromium to
its user cache outside the checkout. Pass `--with-deps` to that recipe on
CI or a Linux host that needs Chromium's system libraries. Playwright's
Firefox driver requires a patched Firefox build. See the
[Playwright browser docs](https://playwright.dev/docs/browsers).

Run `just client-tauri --debug --no-bundle` to compile the Linux desktop
shell locally with the Tauri system dependencies, including the
`webkit2gtk-4.1` development package. `src-tauri` is a standalone Cargo
workspace so the daemon's builds never need WebKitGTK; its `Cargo.toml` carries a
copy of the root lint rules and release profile. The desktop CI job builds the
bundle, then runs `desktop-lint` and `desktop-test`.
