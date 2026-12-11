//! Files HTTP routes. crate::files owns filesystem and process policy.
mod browse;
mod find;
mod git;
mod mutations;
mod preview;
mod search;

pub(crate) use browse::browse;
pub(crate) use find::find_files;
pub(crate) use git::{git_mutation, git_patch, git_status};
pub(crate) use mutations::{create_file, remove_file, rename_file};
pub(crate) use preview::{file_stat, read_file, read_image, save_text};
pub(crate) use search::search;
