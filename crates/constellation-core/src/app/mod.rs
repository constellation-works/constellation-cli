//! Defines one app per subject; imports composition, host, next and remote.
//!
//! The apps: one per subject a user names on the command line.
//!
//! An app's public surface is its `Command`, `Outcome` and `Error` and one
//! `exec`, which forwards to the kit's chokepoint ([`cw_app::exec`]); the app
//! implements [`cw_app::App`] to say which commands are audited, how to run
//! one and what an outcome acted on. A flow reads through the host's
//! registry and ports, decides with the app's pure `rule`, and commits in
//! one store write. There is no `app/common`, `app/shared` or `app/util`:
//! code two apps need goes to the lower app.
//!
//! From lowest: `home` (the home directory), `tool` (the four tools, over
//! `home`), `catalog` (the plugin catalogs), `plugin` (finding and installing
//! plugins, over `catalog` and `tool`), `template` (the trees `init` copies),
//! `hub` (Hubs, and the workspace engine nodes share: identity, manifests,
//! the Orbit binding and the setup steps, over `home`, `template` and `tool`),
//! `node` (workspaces in a Hub, over `hub`), and `status`, which asks `home`,
//! `tool`, `plugin` and `hub` for their parts. An app reaches a lower one
//! only through what the lower app's `mod.rs` exports, never through one of
//! its submodules; `scripts/check-dependency-direction.sh` enforces it.

pub mod catalog;
pub mod home;
pub mod hub;
pub mod node;
pub mod plugin;
pub mod status;
pub mod template;
pub mod tool;

/// A listing and the registry rows rejected from the same snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing<T> {
    /// The readable records.
    pub items: T,
    /// Invalid records that make the registry incomplete.
    pub rejected: Vec<constellation_store::RejectedRecord>,
}

impl<T> Listing<T> {
    /// Attach all rejected rows from the snapshot used for the listing.
    pub(crate) fn from_snapshot(
        items: T,
        snapshot: &constellation_store::Snapshot,
    ) -> Result<Self, cw_base::Error> {
        Ok(Self {
            items,
            rejected: snapshot.bad_records()?,
        })
    }
}
