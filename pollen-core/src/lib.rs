//! What pollen decides and deploys: the config, the rules a skill and an agent
//! follow, the plan of each directory and its deployment. A host makes the
//! sources available through [`source::Materializer`].

pub mod agent;
pub mod config;
pub mod deploy;
pub mod discovery;
pub mod hidden;
pub mod plan;
pub mod schema;
pub mod skill;
pub mod source;
pub mod state;
pub mod update;
pub mod version;
