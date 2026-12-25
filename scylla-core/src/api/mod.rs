//! The API of the server: the gRPC, gRPC-Web, HTTP/JSON and browser routes on one port, their
//! layers, and the conversions between the proto messages and the domain.

mod edition_routes;
pub(crate) mod icons;
mod json;
mod json_tokens;
mod layers;
pub mod parse;
mod reflection;
mod request_log;
mod serve;
mod tasks;
pub(crate) mod web;

pub use serve::{run, sealer, serve, ServeOptions};
