# Packaging and releases

GitHub Actions tests, builds, attests, and publishes versioned releases.
Start with [Build from source](build.md) for the toolchain and checks.

## Versioned GitHub releases

### Prepare a version

1. Finish the `CHANGELOG.md` entry and set its date to the release day, just
   before tagging. It supplies the release description; the tooling compares
   neither date with the tag and appends the install and verification links itself.
2. Run `just release-bump-version {{#constant release_version}}`, then
   `just generate-all`. Review and commit the changes on `main`.
3. Tag the commit `{{#constant release_tag}}`. HEAD must have exactly one release
   version tag, matching the product versions and any `VERSION` override.
4. Push `main`, then the tag:

   ```sh
   git push origin main
   git push origin {{#constant release_tag}}
   ```

The **Release** workflow requires the tagged commit to belong to `origin/main`.
It resolves one commit, runs the reusable test workflow against it, and then
builds Arch, Debian, and Fedora packages for x86_64, and Debian and Fedora packages
for ARM64 on a native ARM runner. The test workflow runs the Rust tests on both
architectures. Each architecture also builds the desktop app once on Debian 13 and
packages it as `slopworld` for the same distributions. An assemble job combines the packages with the standalone
`install.py` installer, release notes, `SHA256SUMS`, and `release.json`. A tagged release also
publishes the multi-architecture container image `ghcr.io/droserasprout/slopworld`
from `docker/Dockerfile`, tagged with the version and `latest`. Native
packages compile in their distribution containers. The build consumes committed
artwork and checks protocol outputs and the documentation book.
Run generators and review their changes before tagging; CI does not regenerate
artwork with a different host renderer.

GitHub signs provenance attestations for the packages, `SHA256SUMS`, release
notes, and `release.json`. The manifest records the commit, version, and file
hashes. The workflow then publishes and attests the sidecar image for
`linux/amd64` and `linux/arm64`.

A separate publication job downloads the exact build artifact by ID, checks its
manifest and checksums, and verifies each file's attestation against the source
commit, tag, and release workflow. It creates the GitHub release without
rebuilding. A failed test, package build, image build, or attestation prevents
GitHub release publication. The image may already exist if a later step fails.

Existing GitHub releases are never replaced and missing remote tags are never
recreated by CI. Retry a failed tag run from the Actions page. If a release exists
with incomplete assets, inspect and repair it explicitly.

After publication, the **site** job of the same run rebuilds the book and
`install.py` from the tagged commit and deploys them to production
[slopworld.space](https://slopworld.space/docs/). Each deploy replaces the whole site.

### After the tag run

1. Wait for the **Release** run to finish, including the **site** job.
2. Check the GitHub release: the version, the description, and the assets listed above.
3. Check that `ghcr.io/droserasprout/slopworld` has the `{{#constant release_version}}`
   and `latest` tags.
4. First release only: GitHub creates the container package as private, and has no
   API to change that. In the package's **Package settings**, change its visibility
   to **Public** before announcing the release. Then check that an anonymous pull works:

   ```sh
   docker logout ghcr.io
   docker pull ghcr.io/droserasprout/slopworld:{{#constant release_version}}
   ```

5. Check that the site serves the tagged installer and book:

   ```sh
   curl -fsSL https://slopworld.space/install.py \
     | diff - <(git show {{#constant release_tag}}:tools/host/release_installer.py)
   ```

   and that <https://slopworld.space/docs/development/releases.html> shows
   `{{#constant release_version}}`. If the **site** job failed, re-run it from the
   Actions page, or run the **Documentation** workflow manually on `main`.

### Preview without publication

Run **Release** manually from the Actions page to build a preview.
To prepare a new unreleased base version, run `just release-bump-version <next-version> true`.
This leaves the changelog untouched; tagged releases still require
dated release notes.
Previews run tests and the same packaging and attestation path, using a version
such as `{{#constant release_version}}-preview-0123456789ab`. They upload a `release-<version>` workflow
artifact retained for 30 days. They do not publish GitHub releases or sidecar
images. Manual runs are previews even when a tag is selected.

### Verify a download

Install GitHub CLI, download the desired package and `SHA256SUMS`, then verify
its provenance against this repository and workflow:

```sh
gh attestation verify slopd-{{#constant release_version}}-x86_64.pkg.tar.zst \
  --repo droserasprout/slopworld \
  --signer-workflow droserasprout/slopworld/.github/workflows/release.yml \
  --source-ref refs/tags/{{#constant release_tag}} \
  --deny-self-hosted-runners
```

Add `--source-digest <commit>` to require a particular source commit. After
downloading all packages, run `sha256sum --check SHA256SUMS` as an additional
integrity check. Checksums alone do not establish who built a file.

The container image's provenance uses `.github/workflows/image.yml` as its signer:

```sh
gh attestation verify oci://ghcr.io/droserasprout/slopworld:{{#constant release_version}} \
  --repo droserasprout/slopworld \
  --signer-workflow droserasprout/slopworld/.github/workflows/image.yml \
  --source-ref refs/tags/{{#constant release_tag}} \
  --deny-self-hosted-runners
```

These attestations identify the build's source and workflow. They do not promise
byte-for-byte reproducibility: distribution repositories and some build images
still receive updates.

<a id="package-contents-and-versions"></a>

### Local release packages

`just release-package` retains the full local generation, validation, and
packaging flow. It requires a clean tagged commit on `main` (or a detached tagged
commit belonging to `main`), an x86_64 Linux build host, and Podman. It packages
x86_64 only; hosted releases add ARM64. Set
`CONTAINER=docker` to use Docker. `CONTAINER`, `CONTAINER_BUILD_ARGS` and
`CONTAINER_RUN_ARGS` are shell words: quote a path with spaces, and add engine options
directly, as in `CONTAINER='podman --remote'`. Nothing in them is expanded. All native packages build in containers. Install [mdBook](contributing.md#documentation) for book
validation. Output goes to
`dist/{{#constant release_version}}/`; set `RELEASE_DIR` to override it.

`just release-publish` also builds locally and publishes through your authenticated
GitHub CLI. It does not produce hosted-build attestations. Prefer pushing a release
tag to use the verifiable CI flow. Local commands never commit changes or move tags;
`just release-publish` creates a missing remote tag at the built commit.

<a id="publish"></a>

## Distribution packages

These commands compile once and build separate `slopd` and `slopctl`
packages without publishing or installing them.
Use `just package-product debian slopctl` (or another distro/product) to build only
one package.
Each needs the [build prerequisites](build.md#prerequisites) and its distribution's
native packaging tools. Commit changes before
packaging to record the source revision. `VERSION` overrides the build version.

Build Debian/Ubuntu and Fedora packages on the oldest distribution release you
intend to support; their library requirements come from the build host.

### Arch packages

Install `base-devel` and `bubblewrap` on Arch, then run:

```sh
just package-arch
```

The packages go to `dist/arch/`; override with `ARCH_DIR`.

### Debian packages

Install `libasound2-dev` and `dpkg-dev` on Debian or Ubuntu, then run:

```sh
just package-debian
```

The packages go to `dist/debian/`; override with `DEB_DIR`.

### Fedora packages

Install `alsa-lib-devel`, `rpm-build`, and `redhat-rpm-config` on Fedora, then run:

```sh
just package-fedora
```

The packages go to `dist/fedora/`; override with `RPM_DIR`.
Follow [Linux installation](../installation/linux.md) to install a package
and start the daemon.
