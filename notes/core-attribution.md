# Attribution

Before using a library or asset, check that its license is compatible with SlopWorld's use
and distribution. Tooling used only in development needs no attribution.

| Artifact | Built by | From |
| --- | --- | --- |
| About page (`web/src/views/settings/pages/about.tsx`) | `just generate-client-attributions` | The daemon, desktop and npm locks, and `tools/licenses/client_components.toml` |
| `THIRD_PARTY_LICENSES` in every package and the sidecar image | `tools/licenses/notices.py`, at release time | The same graphs, with license texts from Cargo's registry sources, `web/node_modules` and the asset license files that `client_components.toml` names |

Vendored fonts and icons keep their license file beside them. The allow-list in `deny.toml`
gates crates through cargo-deny and npm packages through the attributions generator. See the
[third-party licenses guide](../docs/src/development/licenses.md).
