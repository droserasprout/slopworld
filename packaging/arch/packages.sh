# Shared runtime metadata and payload ownership for native source/release packages.
_slopd_desc="SlopWorld session daemon"
# slopd opens libfontconfig at run time, so no tool finds this dependency. Arch's fontconfig
# brings no font, and slopd cannot offer browsers a fallback font without one.
_slopd_depends=('gcc-libs' 'glibc' 'alsa-lib' 'bash' 'bubblewrap' 'dbus' 'fontconfig' 'git'
  'passt' 'ripgrep' 'systemd' 'tmux>=3.7' 'ttf-font')
_slopd_optional=('rtkit: audio scheduling' 'ncspot: Spotify playback'
  'procps-ng: process inspection')
_slopctl_desc="Command-line client for local or remote SlopWorld daemons"
_slopctl_depends=('gcc-libs' 'glibc')
_slopctl_optional=('systemd: read local daemon journal')

# Staged releases select one product; source package functions declare the same
# assignments directly so makepkg can extract split-package .SRCINFO metadata.
_package_metadata() {
  local product="$1"
  local -n description="_${product}_desc" required="_${product}_depends" optional="_${product}_optional"
  pkgdesc="$description"
  depends=("${required[@]}")
  optdepends=("${optional[@]}")
  provides=() conflicts=("$product-git")
  if [[ "$product" = slopd ]]; then depends+=('slopctl'); fi
}

_package_native() {
  local product="$1"
  cd "$srcdir/$pkgbase" || return
  install -Dm755 "target/release/$product" "$pkgdir/usr/bin/$product"
  if [[ "$product" = slopd ]]; then
    install -Dm644 slopd/slopd.service "$pkgdir/usr/lib/systemd/user/slopd.service"
    # Keep the unit's PATH (~/.local/bin first); tools/release/staging.py matches this.
    sed -i 's|^\(ExecStart=.*\) %h/\.local/bin/slopd$|\1 /usr/bin/slopd|' "$pkgdir/usr/lib/systemd/user/slopd.service"
  else
    install -Dm644 "packaging/completions/bash-completion/completions/$product" "$pkgdir/usr/share/bash-completion/completions/$product"
    install -Dm644 "packaging/completions/zsh/site-functions/_$product" "$pkgdir/usr/share/zsh/site-functions/_$product"
    install -Dm644 "packaging/completions/fish/vendor_completions.d/$product.fish" "$pkgdir/usr/share/fish/vendor_completions.d/$product.fish"
  fi
  install -Dm644 README.md "$pkgdir/usr/share/doc/$product/README.md"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$product/LICENSE"
  # build() generates the notices with tools/licenses/notices.py.
  install -Dm644 "target/notices/$product" "$pkgdir/usr/share/licenses/$product/THIRD_PARTY_LICENSES"
}
