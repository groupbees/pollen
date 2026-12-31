//! What pollen decides and deploys: the config, the rules a skill and an agent
//! follow, the plan of each directory and its deployment. A host makes the
//! sources available through [`source::Materializer`].

pub mod agent;
mod archive;
pub mod config;
pub(crate) mod deploy;
pub mod discovery;
pub(crate) mod hidden;
pub mod hook;
pub mod plan;
pub mod schema;
pub mod skill;
pub mod source;
pub mod state;
pub mod update;
pub mod version;
pub mod well_known;
mod yaml;
