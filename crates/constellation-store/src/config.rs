//! Reads the text of config.toml; imports contract and error.
//!
//! `config.toml`, the user's choices ([`Config`]): its name, the text
//! `init` writes, and the parser. Text in, text out: the file tree reads
//! and writes the bytes.

use std::path::Path;

use crate::contract::Config;
use crate::error::Error;

/// The file name of the user's choices in the home directory.
pub const CONFIG_FILE: &str = "config.toml";

/// What `init` writes as `config.toml`: every default, commented.
pub const DEFAULT_CONFIG: &str = r#"# Constellation's defaults, written once by `init`,
# then only read: edit it as you like. An unknown key is an error.

[defaults]
branch = "main"                       # base branch for new workspaces
tools = []                            # tools a new Hub uses unless --tool says otherwise
hub_template = "constellation-hub"    # used by hub init unless --template says otherwise
node_template = "constellation-node"  # used by node init unless --template says otherwise

[skill]
link = true                           # link the guide into each provider's skills folder
"#;

/// The user's choices in `text`, read from `path`.
///
/// # Errors
///
/// `config_invalid` when `text` is not UTF-8 TOML of the expected shape,
/// an unknown key included.
pub fn parse_config(path: &Path, text: &[u8]) -> Result<Config, cw_base::Error> {
    let invalid = |detail: String| Error::Config {
        path: path.to_path_buf(),
        detail,
    };
    let text = std::str::from_utf8(text).map_err(|err| invalid(err.to_string()))?;
    Ok(toml::from_str(text).map_err(|err| invalid(err.message().to_owned()))?)
}
