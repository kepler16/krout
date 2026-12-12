use anyhow::{Result, bail};

pub const DEFAULT_NAMESPACE: &str = "default";

pub fn validate_name(kind: &str, name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !valid {
        bail!("invalid {kind} name `{name}`: use letters, digits, `_`, `-` and `.`");
    }
    Ok(())
}

pub fn qualified(namespace: &str, name: &str) -> String {
    format!("{namespace}/{name}")
}
