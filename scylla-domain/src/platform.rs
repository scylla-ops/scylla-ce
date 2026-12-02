//! The platform: the instance itself, the object of the routes that act on the whole instance,
//! its settings, its legal settings, its mail settings, the consent of the browsers, and the
//! uploaded images and the custom icons.

pub mod consent;
pub mod images;
pub mod legal;
pub mod mail;

use crate::Id;

/// The id of the platform object.
pub type PlatformId = Id<Platform>;

/// The instance. It has one object only, with a fixed id. The instance admins pass each route
/// on it, from Postgres, and a role of the platform level gives a route on it.
#[derive(Clone, Copy, Debug)]
pub struct Platform;

impl Platform {
    /// The id of the only platform object.
    pub const ID: PlatformId = Id::singleton();
}

crate::authz! {
    /// The instance. A feature adds its routes on the instance with `extend Platform`.
    definition platform for Platform {}
}

/// The settings of the instance, which its admins change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstanceSettings {
    /// `true` when the users can create and use personal tokens.
    pub personal_tokens_enabled: bool,
    /// The number of workspaces that one user can create.
    pub workspace_limit: u32,
    /// The number of jobs of one pipeline that wait for an agent, or 0 for no limit.
    pub pending_jobs_limit: u32,
}

/// A change of the settings of the instance. A field that is `None` does not change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstanceSettingsChange {
    /// `true` when the users can create and use personal tokens.
    pub personal_tokens_enabled: Option<bool>,
    /// The number of workspaces that one user can create.
    pub workspace_limit: Option<u32>,
    /// The number of jobs of one pipeline that wait for an agent, or 0 for no limit.
    pub pending_jobs_limit: Option<u32>,
}

crate::authz! {
    /// The routes on the settings of the instance.
    extend Platform as SettingsHolder {
        /// The route `GetInstanceSettings`.
        permission get_instance_settings = nil;
        /// The route `UpdateInstanceSettings`.
        permission update_instance_settings = nil;
    }
}
