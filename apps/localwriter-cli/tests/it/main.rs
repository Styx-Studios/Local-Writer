#[path = "../common/mod.rs"]
mod common;

#[cfg(unix)]
mod closed_stdout;
mod convert_fields;
mod convert_region;
mod help;
mod mold;
#[cfg(all(unix, not(target_os = "macos")))]
mod non_utf8_args;
mod own_folders;
mod picture_then_typing;
mod text_tracked;
