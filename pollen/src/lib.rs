//! Deploy Agent Skills from git repositories, local directories and
//! well-known discovery indexes, and agent definitions from git repositories
//! and local directories, declaratively, from a single `pollen.yaml`.

pub mod cli;
pub mod command;
pub mod credentials;
pub mod http;
pub mod shutdown;
pub mod source;
pub mod user_dirs;
