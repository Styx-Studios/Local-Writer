//! How every test starts the program.

use std::process::Command;

/// `localwriter-cli`, with folders of the test's own where it would look for the person's: their
/// dictionaries and settings neither change a result nor are read. Nothing creates the folder
/// unless the program writes to it.
pub fn cli() -> Command {
    let own = std::env::temp_dir().join(format!("localwriter-cli-home-{}", std::process::id()));
    let mut c = Command::new(env!("CARGO_BIN_EXE_localwriter-cli"));
    for var in ["APPDATA", "LOCALAPPDATA", "HOME", "USERPROFILE", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        c.env(var, &own);
    }
    for var in ["LOCALWRITER_DICTIONARIES", "LOCALOFFICE_DICTIONARIES"] {
        c.env_remove(var);
    }
    c
}
