# Shared settings and script environment. Domain files own recipes.
# Export user settings to component recipes and workflow scripts.

export BIN := env("BIN", env("HOME") + '/.local/bin')
export UNITS := env("UNITS", env("HOME") + '/.config/systemd/user')

# Which half of the split every build, install and run target follows.
export BUILD := env("BUILD", 'debug')
build_mode := if BUILD =~ '^(debug|release)$' { BUILD } else { error('BUILD must be exactly debug or release; got ' + BUILD) }
export CARGOFLAGS := if build_mode == 'release' { '--release' } else { '' }
# Cargo runs in slopd/, which anchors a relative CARGO_TARGET_DIR.
cargo_target_dir := env("CARGO_TARGET_DIR", "")
target_root := if cargo_target_dir == '' { 'target' } else if cargo_target_dir =~ '^/' { cargo_target_dir } else { 'slopd/' + cargo_target_dir }
export TARGET := target_root + '/' + build_mode
export SLOPCTL := TARGET + '/slopctl'
# Share eligible compiler results while retaining per-checkout Cargo build state.
# An explicit wrapper (including an empty value) takes precedence.
export RUSTC_WRAPPER := env("RUSTC_WRAPPER", `command -v sccache || true`)
# aws-lc-sys otherwise links a system aws-lc when it finds one, which can lack symbols
# its bindings need; build the bundled copy unless told otherwise.
export AWS_LC_SYS_USE_SYSTEM := env("AWS_LC_SYS_USE_SYSTEM", "0")
export SCCACHE_DIR := env("SCCACHE_DIR", env("HOME") + '/.cache/sccache')
export COVERAGE_DIR := env("COVERAGE_DIR", 'coverage')
# Shared version override.
export VERSION := env("VERSION", "")

# Workflow scripts invoke Just through this executable.
export JUST_CMD := just_executable()
