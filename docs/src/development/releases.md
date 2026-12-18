# Packaging and releases

## Versioned GitHub releases

### Prepare a version

1. Date the `CHANGELOG.md` entry the release day. It becomes the release
   description, plus install and verification links.
2. Run `just release-bump-version {{#constant release_version}}` and `just generate-all`;
   review and commit on `main`. CI checks, but never regenerates, artwork.
3. Tag the commit `{{#constant release_tag}}`. HEAD must carry exactly one release tag,
   matching the product versions and any `VERSION` override.
4. Push `main`, then the tag:

   ```sh
   git push origin main
   git push origin {{#constant release_tag}}
   ```

**Release** needs the tag on `origin/main`. It tests the commit and builds Arch,
Debian and Fedora packages for x86_64, Debian and Fedora for ARM64, and the desktop
app `slopworld` (built on Debian 13) for both. It adds `install.py`, notes,
`SHA256SUMS` and `release.json` (commit, version, hashes), attests all and pushes
`ghcr.io/droserasprout/slopworld` for amd64 and arm64, tagged with the version and `latest`.

Publication verifies that artifact and creates the release without rebuilding. A
failure stops it (the image may be pushed already). CI never replaces a release or
recreates a tag: retry from Actions; fix partial releases by hand.

The **site** job then replaces [slopworld.space](https://slopworld.space/docs/)
with the tag's book and `install.py`. **Documentation** redeploys it from each push
to `main` that touches the site.

### After the tag run

1. When **Release** and its **site** job finish, check the GitHub release's version,
   description and assets, and the image's `{{#constant release_version}}` and `latest` tags.
2. First release only: GitHub creates the image package private, with no API to
   change it. Set it **Public** in **Package settings**, then pull anonymously:

   ```sh
   docker logout ghcr.io
   docker pull ghcr.io/droserasprout/slopworld:{{#constant release_version}}
   ```

3. Check that <https://slopworld.space/docs/development/releases.html> shows
   `{{#constant release_version}}` and the installer matches. If **site** failed,
   re-run it or run **Documentation** on `main`.

   ```sh
   curl -fsSL https://slopworld.space/install.py \
     | diff - <(git show {{#constant release_tag}}:tools/host/release_installer.py)
   ```

### Preview without publication

A manual **Release** run is a preview, even on a tag: version
`{{#constant release_version}}-preview-0123456789ab`, output in a `release-<version>`
artifact kept 30 days, nothing published.

`just release-bump-version <next-version> true` starts an unreleased version,
changelog untouched.

### Verify a download

Verify provenance with GitHub CLI:

```sh
gh attestation verify slopd-{{#constant release_version}}-x86_64.pkg.tar.zst \
  --repo droserasprout/slopworld \
  --signer-workflow droserasprout/slopworld/.github/workflows/release.yml \
  --source-ref refs/tags/{{#constant release_tag}} \
  --deny-self-hosted-runners
```

- `--source-digest <commit>` pins the source commit.
- For the image, verify `oci://ghcr.io/droserasprout/slopworld:{{#constant release_version}}`
  with the same flags and `--signer-workflow droserasprout/slopworld/.github/workflows/image.yml`.
- `sha256sum --check SHA256SUMS` checks integrity, not the builder.
- Builds are attested, not byte-for-byte reproducible.

<a id="package-contents-and-versions"></a>

### Local release packages

`just release-package` runs the release flow locally, x86_64 only. It needs a clean tagged commit in `main`, an x86_64 Linux host, Podman
and [mdBook](contributing.md#documentation). Output goes to
`dist/{{#constant release_version}}/` or `RELEASE_DIR`.

`CONTAINER=docker` uses Docker. `CONTAINER`, `CONTAINER_BUILD_ARGS` and
`CONTAINER_RUN_ARGS` are unexpanded shell words (`CONTAINER='podman --remote'`).

`just release-publish` also publishes through your GitHub CLI, without hosted
attestations, and creates a missing remote tag at the built commit. Local commands
never commit or move tags. Prefer pushing a tag.

<a id="publish"></a>

## Distribution packages

These build unpublished `slopd` and `slopctl` packages (`just package-product debian
slopctl` builds one), given the [build prerequisites](build.md#prerequisites) and
the tools below. Commit first to
record the revision; `VERSION` overrides the version. Build on the oldest release
you support, since library requirements come from the build host.

| Distribution | Install | Run | Output (override) |
| --- | --- | --- | --- |
| <a id="arch-packages"></a>Arch | `base-devel`, `bubblewrap` | `just package-arch` | `dist/arch/` (`ARCH_DIR`) |
| <a id="debian-packages"></a>Debian/Ubuntu | `dpkg-dev` | `just package-debian` | `dist/debian/` (`DEB_DIR`) |
| <a id="fedora-packages"></a>Fedora | `rpm-build`, `redhat-rpm-config` | `just package-fedora` | `dist/fedora/` (`RPM_DIR`) |
