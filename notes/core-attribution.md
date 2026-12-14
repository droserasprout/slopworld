# Attribution

Before using a library or asset, check that its license is compatible with
SlopWorld's use and distribution. The About page
(`web/src/views/settings/pages/about.tsx`) lists runtime dependencies, bundled assets
and their licenses with links; `just generate-client-attributions` builds it from the
daemon, desktop and npm locks plus `tools/licenses/client_components.toml`.
Every package and the sidecar image also ship `THIRD_PARTY_LICENSES`, generated at
release time by `tools/licenses/notices.py` from the same graphs. It reads license texts
from Cargo's registry sources, `web/node_modules`, and the vendored asset license files
that `client_components.toml` names. Vendored fonts and icons keep their license file
beside them. `deny.toml`'s allow-list gates crates (cargo-deny) and npm packages
(the attributions generator). See the
[third-party licenses guide](../docs/src/development/licenses.md).
Development-only tooling needs no About entry.
