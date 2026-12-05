# Attribution

Before using a library or asset, check that its license is compatible with
SlopWorld's use and distribution. The About page
(`web/src/views/settings/pages/about.tsx`) lists runtime dependencies, bundled assets
and their licenses with links; `just generate-client-attributions` builds it from the
daemon, desktop and npm locks plus `tools/licenses/client_components.toml`. The
repository does not vendor third-party license texts. `slopcar` ships without the
client, so `just generate-sidecar-licenses` embeds its dependency notices in the binary.
Development-only tooling needs no About entry.
