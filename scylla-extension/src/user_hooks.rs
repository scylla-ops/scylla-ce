//! The builder methods of the hooks of a user: its sign-up, its deletion, and the export of its data.

use std::sync::Arc;

use crate::{AfterDeleteUser, AfterSignUp, EditionBuilder, ExportUser};

impl EditionBuilder {
    /// Adds an `AfterSignUp` hook: it follows each account that a person makes for itself.
    pub fn after_sign_up(mut self, hook: Arc<dyn AfterSignUp>) -> Self {
        self.hooks.add_after_sign_up(hook);
        self
    }

    /// Adds an `AfterDeleteUser` hook: it follows each deletion of a user.
    pub fn after_delete_user(mut self, hook: Arc<dyn AfterDeleteUser>) -> Self {
        self.hooks.add_after_delete_user(hook);
        self
    }

    /// Adds an `ExportUser` hook: it adds a part to each export of the data of a user.
    pub fn export_user(mut self, hook: Arc<dyn ExportUser>) -> Self {
        self.hooks.add_export_user(hook);
        self
    }
}
