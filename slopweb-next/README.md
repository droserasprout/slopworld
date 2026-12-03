# slopweb-next

RimWorld-free SlopWorld client prototype: Solid 2 + TypeScript in a Tauri 2 shell.
It talks to `slopd` over the existing Protobuf HTTP/WebSocket contract and needs no
game install.

Scope of this prototype: session list with live state, one terminal pane (render,
keys, paste, resize, history scroll), automatic reconnect. No world, no splits, no
settings yet.

## Layout

| Path | Owns |
| --- | --- |
| `src/protocol/` | `gen/` is generated from `shared/slopworld.proto` (`npm run generate`); `wire.ts` pairs routes with schemas. |
| `src/transport/` | Byte transport. `tauri.ts` (IPC to Rust) or `browser.ts` (same-origin proxy). Credentials never reach page code. |
| `src/hub/` | Framework-free connection coordinator: generations, catalog freshness, terminal feeds. |
| `src/terminal/` | Row parser (`sgr.ts`, port of the mod's `Sgr.cs`), row deltas, key mapping, canvas renderer. |
| `src/ui/` | Solid views. `reactive.ts` adapts hub values to signals. |
| `src-tauri/` | Shell. `daemon.rs` reads the endpoint descriptor, holds the token, forwards HTTP, relays the socket and reuses `slopd/src/shared/socket_deflate.rs`. |

## Run

```sh
npm install
npm test                 # parser, deltas, keys, hub ordering
npm run dev              # browser mode; Vite proxies /api and /ws with the token
npm run tauri dev        # desktop shell (needs webkit2gtk-4.1)
```

Both modes read `$SLOPWEB_NEXT_ENDPOINT`, else `~/.config/slopworld/endpoints/local.toml`.

## Solid 2 notes

Solid 2 is not Solid 1 and not React. Before editing views, read
`node_modules/solid-js/CHEATSHEET.md`. Key traps: two-argument `createEffect`, no
signal writes in component bodies or computations, `onSettled` for setup/teardown,
don't destructure props, `<For>` callback shapes depend on keying.
