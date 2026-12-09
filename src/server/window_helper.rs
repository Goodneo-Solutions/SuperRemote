//! SuperRemote: single windows when this process cannot capture them itself
//! (docs/DESIGN.md 3.6).
//!
//! Installed on Windows, the device's process runs as SYSTEM in the person's session, and
//! the system gives SYSTEM no window capture. The window work is then done by a helper: this
//! executable started as the person at the machine (`--window-helper`), which lists, focuses,
//! resizes and captures windows for the device's process.
//!
//! - Commands go over a named pipe the device's process makes (`client`), answered by the
//!   helper (`host`): the messages of `protocol`.
//! - Pictures come back in shared memory, one region for each capture: the layout of `frame`.
//!
//! `window_service` chooses between this and the capture in its own process; nothing else
//! calls into here.

pub mod frame;
pub mod protocol;

#[cfg(windows)]
pub mod client;
#[cfg(windows)]
pub mod host;

/// What the helper's pipe is named after: `_window_helper_<pid of the device's process>_<8 hex>`.
pub const IPC_POSTFIX_PREFIX: &str = "_window_helper_";

/// Whether `postfix` names a helper's pipe.
pub fn is_ipc_postfix(postfix: &str) -> bool {
    let Some(rest) = postfix.strip_prefix(IPC_POSTFIX_PREFIX) else {
        return false;
    };
    let Some((pid, random)) = rest.split_once('_') else {
        return false;
    };
    !pid.is_empty()
        && pid.len() <= 10
        && pid.bytes().all(|b| b.is_ascii_digit())
        && random.len() == 8
        && random
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `name` is a name the helper gives a region of shared memory.
pub fn is_region_name(name: &str) -> bool {
    name.starts_with("sr_window_")
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_and_region_names_are_checked() {
        assert!(is_ipc_postfix("_window_helper_1234_0a1b2c3d"));
        assert!(!is_ipc_postfix("_window_helper_1234_0A1B2C3D"));
        assert!(!is_ipc_postfix("_window_helper_1234_0a1b2c3"));
        assert!(!is_ipc_postfix("_window_helper__0a1b2c3d"));
        assert!(!is_ipc_postfix("_window_helper_12x4_0a1b2c3d"));
        assert!(!is_ipc_postfix("_window_helper_1234_0a1b2c3d\\..\\x"));
        assert!(!is_ipc_postfix("_service"));
        assert!(!is_ipc_postfix(""));

        assert!(is_region_name("sr_window_77_00ff00ff00ff00ff"));
        assert!(!is_region_name("sr_window_77\\x"));
        assert!(!is_region_name("Global\\sr_window_77"));
        assert!(!is_region_name(&format!("sr_window_{}", "a".repeat(64))));
    }
}
