# Packaging and releases

Pushing a version tag publishes a release: GitHub Actions builds the packages and the
container image, creates the GitHub release and updates the website. You can also build
packages on your own machine.

## Versioned GitHub releases

### Prepare a version

1. In `CHANGELOG.md`, give the version's entry the date of the release. The entry becomes
   the release description, together with links for installing and verifying.
2. Run `just release-bump-version {{#constant release_version}}` and `just generate-all`.
   Review the changes and commit them on `main`. CI checks the artwork but does not
   generate it.
3. Tag the commit `{{#constant release_tag}}`. It must have exactly one release tag, which
   matches the version in the products and in `VERSION`, if you set it.
4. Push `main`, then the tag:

   ```sh
   git push origin main
   git push origin {{#constant release_tag}}
   ```

### What the release workflow does

The **Release** workflow needs the tag to be on `origin/main`. It tests the commit and then
builds:

- packages for Arch, Debian and Fedora on x86_64, and for Debian and Fedora on ARM64;
- packages of the desktop app, `slopworld`, for both, on Debian 13;
- the image `ghcr.io/droserasprout/slopworld` for amd64 and arm64, tagged with the version
  and `latest`.

It adds `install.py`, the release notes, `SHA256SUMS` and `release.json`, which has the
commit, version and hashes. It attests all of them. Then it verifies this build and creates
the release from it, without building again.

A failure stops the release, but the image may have been pushed by then. CI never replaces a
release or creates a tag again. Retry the run in Actions, and repair a partial release by
hand.

Last, the **site** job updates [slopworld.space](https://slopworld.space/docs/) with the
book and `install.py` from the tag. After that, each push to `main` that changes the site
deploys it again through the **Documentation** workflow.

### After the tag run

1. When **Release** and its **site** job have finished, check the version, description and
   files of the GitHub release, and the image's `{{#constant release_version}}` and `latest`
   tags.
2. After the first release only, make the image public. GitHub creates it as private and has
   no API to change that. Choose **Public** in **Package settings**, then check that you can
   pull it without logging in:

   ```sh
   docker logout ghcr.io
   docker pull ghcr.io/droserasprout/slopworld:{{#constant release_version}}
   ```

3. Check that <https://slopworld.space/docs/development/releases> shows
   `{{#constant release_version}}`, and that the installer is the one from the tag:

   ```sh
   curl -fsSL https://slopworld.space/install.py \
     | diff - <(git show {{#constant release_tag}}:tools/host/release_installer.py)
   ```

   If **site** failed, run it again, or run **Documentation** on `main`.

### Preview without publication

A **Release** run that you start by hand is a preview, even on a tag. It publishes nothing.
Its version looks like `{{#constant release_version}}-preview-0123456789ab`, and its files
are kept for 30 days in an artifact named `release-<version>`.

To start work on a version that is not released yet, run
`just release-bump-version <next-version> true`. It leaves the changelog alone.

### Verify a download

GitHub CLI can verify that a file was built by this repository's release workflow:

```sh
gh attestation verify slopd-{{#constant release_version}}-x86_64.pkg.tar.zst \
  --repo droserasprout/slopworld \
  --signer-workflow droserasprout/slopworld/.github/workflows/release.yml \
  --source-ref refs/tags/{{#constant release_tag}} \
  --deny-self-hosted-runners
```

- Add `--source-digest <commit>` to require one source commit.
- For the image, verify
  `oci://ghcr.io/droserasprout/slopworld:{{#constant release_version}}` with the same
  options, but with
  `--signer-workflow droserasprout/slopworld/.github/workflows/image.yml`.
- `sha256sum --check SHA256SUMS` finds damaged files, but does not say who built them.
- Builds are attested, but building again does not give identical files.

<a id="package-contents-and-versions"></a>

### Local release packages

`just release-package` runs the release process on your machine, for x86_64 only. It needs an
x86_64 Linux host, Podman, [mdBook](contributing.md#documentation) and a clean, tagged commit
in `main`. The files are written to `dist/{{#constant release_version}}/`, or to
`RELEASE_DIR`.

To use Docker, set `CONTAINER=docker`. `CONTAINER`, `CONTAINER_BUILD_ARGS` and
`CONTAINER_RUN_ARGS` can hold several words, such as `CONTAINER='podman --remote'`, but the
shell does not expand them.

`just release-publish` also publishes the release with your GitHub CLI. Such a release has no
attestations from GitHub. If the tag is missing on GitHub, it is created at the commit that
was built. Local commands never commit or move tags. Pushing a tag is the better way.

<a id="publish"></a>

## Distribution packages

These recipes build `slopd` and `slopctl` packages for your own use. They need the [build
prerequisites](build.md#prerequisites) and the packages in the table.

| Distribution | Install | Run | Output (override) |
| --- | --- | --- | --- |
| <a id="arch-packages"></a>Arch | `base-devel`, `bubblewrap` | `just package-arch` | `dist/arch/` (`ARCH_DIR`) |
| <a id="debian-packages"></a>Debian/Ubuntu | `dpkg-dev` | `just package-debian` | `dist/debian/` (`DEB_DIR`) |
| <a id="fedora-packages"></a>Fedora | `rpm-build`, `redhat-rpm-config` | `just package-fedora` | `dist/fedora/` (`RPM_DIR`) |

- `just package-product debian slopctl` builds only one of them.
- Commit first, so that the package records the right revision. `VERSION` sets another
  version.
- Build on the oldest release you want to support, because the package requires the library
  versions of the machine it was built on.
