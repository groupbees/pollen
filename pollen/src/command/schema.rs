use anyhow::Result;
use pollen_core::schema;

/// # Errors
///
/// When the schema document cannot be serialised.
pub fn run() -> Result<()> {
    print!("{}", schema::rendered()?);
    Ok(())
}
