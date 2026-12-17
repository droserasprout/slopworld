//! Read the mount arguments emitted by bind planning, in Bubblewrap application order.

use std::path::Path;

pub(super) enum MountArg<'a> {
    Bind { source: &'a Path, guest: &'a Path },
    Private(&'a Path),
}

impl MountArg<'_> {
    pub(super) fn guest(&self) -> &Path {
        match self {
            Self::Bind { guest, .. } | Self::Private(guest) => guest,
        }
    }
}

pub(super) fn mount_args<'a>(
    args: impl IntoIterator<Item = &'a String>,
) -> impl Iterator<Item = MountArg<'a>> {
    let mut args = args.into_iter().map(String::as_str);
    std::iter::from_fn(move || {
        while let Some(arg) = args.next() {
            match arg {
                "--bind" | "--ro-bind" | "--dev-bind" | "--bind-try" | "--ro-bind-try"
                | "--dev-bind-try" => {
                    return Some(MountArg::Bind {
                        source: Path::new(args.next()?),
                        guest: Path::new(args.next()?),
                    });
                }
                "--tmpfs" | "--dir" | "--proc" | "--dev" => {
                    return Some(MountArg::Private(Path::new(args.next()?)));
                }
                "--perms" | "--uid" | "--gid" | "--chdir" | "--remount-ro" | "--args" => {
                    args.next()?;
                }
                "--setenv" => {
                    args.nth(1)?;
                }
                _ => {}
            }
        }
        None
    })
}
