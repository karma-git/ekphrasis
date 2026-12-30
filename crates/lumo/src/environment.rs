//! Read settings from older installations without mutating the process environment.
use std::{env, ffi::OsString};

/// An explicit Lumo value, including an empty one, always wins. The custom
/// endpoint and its key must come from the same namespace during an upgrade.
pub fn var_os(name: &str) -> Option<OsString> {
    env::var_os(name).or_else(|| {
        let suffix = name.strip_prefix("LUMO_")?;
        if matches!(suffix, "OPENAI_BASE_URL" | "COMPATIBLE_API_KEY")
            && (env::var_os("LUMO_OPENAI_BASE_URL").is_some()
                || env::var_os("LUMO_COMPATIBLE_API_KEY").is_some())
        {
            return None;
        }
        env::var_os(format!("EKPHRASIS_{suffix}"))
    })
}

pub fn var(name: &str) -> Result<String, env::VarError> {
    var_os(name)
        .ok_or(env::VarError::NotPresent)?
        .into_string()
        .map_err(env::VarError::NotUnicode)
}
