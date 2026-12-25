//! The composition contract between a binary root and the shared node
//! runtime ([`crate::runtime::run_config`]).
//!
//! This carries only the policy the extracted server code already needs
//! parameterized. The desktop-profile fields (event sink, host config, bind
//! hooks, profile file names, log prefix) arrive with the engine-composition
//! PR; until then every consumer uses [`NodeProfile::server`].

/// Policy knobs that differ per host binary, independent of the run
/// parameters in [`crate::config::NodeConfig`].
#[derive(Clone, Debug)]
pub struct NodeProfile {
    /// Refuse a data dir that holds a Desktop Engine discovery lock
    /// (`engine.lock.json`): exactly one SQLite writer may own a data dir.
    /// The server profile refuses; the desktop engine must not refuse its
    /// own dir.
    pub refuse_desktop_dir: bool,
}

impl NodeProfile {
    /// The `mundus-server` profile — current server behavior, unchanged.
    pub fn server() -> Self {
        Self {
            refuse_desktop_dir: true,
        }
    }
}
