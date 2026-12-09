//! The NSH host seam: everything the Manager asks of the page host, in one
//! place.
//!
//! These are `nsh-platform-gpui`'s names, re-exported — the crate adds no code
//! of its own. It is still not a formality: it is the one file that moves when
//! NSH moves, so `manager/src` imports *a host*, not a version of one. That
//! seam used to be `imago-nsh`, a crate in the `makekosmos/imago` fork; the
//! fork is dead (MNDS-8), NSH 0.9.0 comes from crates.io, and the seam moved
//! here, into the workspace that uses it.
//!
//! The page layer those pages are built from — palettes, types, icons, the
//! settings vocabulary — is TypeScript and lives in `manager/ui/nsh-ui`.

pub use nsh_platform_gpui::{
    App as NshApp, AppOptions, AppView, Bundle, ComponentContext, NativeComponent,
};
