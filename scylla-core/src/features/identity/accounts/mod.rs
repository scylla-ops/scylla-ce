//! The accounts feature: users with a profile, a handle and an email, passwords, the one-time
//! links of the mails, the deletion of a user, `AccountService` and `ProfileService`.

mod avatar;
mod context;
mod convert;
mod credentials;
mod deletion;
mod grpc;
mod least_time;
mod letter;
pub(crate) mod mails;
mod manage;
mod one_time;
mod password;
mod personal;
mod profile;
mod reset;
mod service;
mod store;
mod verification;

pub(crate) use avatar::keep_photo;
pub use context::{AccountContext, AccountSettings};
pub(crate) use convert::{profile_change, session};
pub(crate) use credentials::{verify_password, Checked};
pub(crate) use deletion::delete_user;
pub(crate) use grpc::{cookie_origin_is_allowed, deliver, server as account_server, to_proto};
pub(crate) use manage::{change_profile, get_user, list_users, revoke_sessions};
pub(crate) use personal::give_at_first_proof;
pub use personal::PERSONAL;
pub(crate) use profile::server as profile_server;
pub(crate) use reset::send_reset;
pub use service::{create_admin, create_user};
pub(crate) use service::{created, insert_user, refused, signed_in};
pub(crate) use store::{
    account_of_email, find_user, lock_user, record_sign_in, set_sign_up_source, set_status,
    verified_emails, EmailAccount,
};
