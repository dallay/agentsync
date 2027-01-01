//! Shared internal marketplace catalog discovery, parsing, and validation helpers.
//!
//! Both APM marketplace previews (`crate::apm::marketplace`) and plugin installation
//! (`crate::plugins`) consume these helpers so manifest discovery, size limits,
//! duplicate-key rejection, source extraction, path normalization, and primitive
//! validators stay consistent.

use crate::diagnostics::open_root_directory;
use anyhow::{Result, anyhow, ensure};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::fs::OpenOptions;
use serde::Deserialize;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::io::Read;
use std::path::Path;
use url::Url;

/// Maximum allowed size of a `marketplace.json` manifest (256 KiB).
pub(crate) const MAX_CATALOG_SIZE: usize = 256 * 1024;

/// Supported relative paths for a marketplace catalog manifest.
pub(crate) const MANIFEST_CANDIDATES: [&str; 2] = [
    ".agents/plugins/marketplace.json",
    ".claude-plugin/marketplace.json",
];

/// Conventional plugin directory names that represent unsupported components.
pub(crate) const UNSUPPORTED_CONVENTIONAL_COMPONENTS: &[&str] =
    &["agents", "commands", "hooks", "lsp", "apps"];

/// Additional manifest keys in `plugin.json` that represent unsupported components.
pub(crate) const UNSUPPORTED_MANIFEST_SERVER_KEYS: &[&str] = &["lspServers", "mcpServers"];

/// Unsupported component keys declared directly on a `marketplace.json` plugin entry.
pub(crate) const UNSUPPORTED_MARKETPLACE_COMPONENT_KEYS: &[&str] = &[
    "agents",
    "commands",
    "hooks",
    "lspServers",
    "mcpServers",
    "apps",
];

/// A discovered and strictly parsed marketplace manifest.
pub(crate) struct MarketplaceManifest {
    pub(crate) path: String,
    pub(crate) object: Map<String, Value>,
}

struct StrictJsonValue(Value);

impl<'de> Deserialize<'de> for StrictJsonValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct StrictJsonVisitor;

        impl<'de> Visitor<'de> for StrictJsonVisitor {
            type Value = StrictJsonValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON value without duplicate object keys")
            }

            fn visit_bool<E>(self, value: bool) -> std::result::Result<Self::Value, E> {
                Ok(StrictJsonValue(Value::Bool(value)))
            }

            fn visit_i64<E>(self, value: i64) -> std::result::Result<Self::Value, E> {
                Ok(StrictJsonValue(Value::Number(value.into())))
            }

            fn visit_u64<E>(self, value: u64) -> std::result::Result<Self::Value, E> {
                Ok(StrictJsonValue(Value::Number(value.into())))
            }

            fn visit_f64<E>(self, value: f64) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                serde_json::Number::from_f64(value)
                    .map(Value::Number)
                    .map(StrictJsonValue)
                    .ok_or_else(|| E::custom("invalid JSON number"))
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E> {
                Ok(StrictJsonValue(Value::String(value.to_string())))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E> {
                Ok(StrictJsonValue(Value::String(value)))
            }

            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(StrictJsonValue(Value::Null))
            }

            fn visit_seq<A>(self, mut sequence: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element::<StrictJsonValue>()? {
                    values.push(value.0);
                }
                Ok(StrictJsonValue(Value::Array(values)))
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut object = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if object.contains_key(&key) {
                        return Err(serde::de::Error::custom("duplicate JSON object key"));
                    }
                    let value = map.next_value::<StrictJsonValue>()?;
                    object.insert(key, value.0);
                }
                Ok(StrictJsonValue(Value::Object(object)))
            }
        }

        deserializer.deserialize_any(StrictJsonVisitor)
    }
}

/// Parse a marketplace manifest string into a JSON object, enforcing the 256 KiB size cap
/// and rejecting duplicate JSON object keys.
pub(crate) fn parse_manifest_object(content: &str) -> Result<Map<String, Value>> {
    ensure!(
        content.len() <= MAX_CATALOG_SIZE,
        "marketplace catalog is too large"
    );
    let value = serde_json::from_str::<StrictJsonValue>(content)
        .map_err(|_| anyhow!("invalid marketplace catalog JSON"))?
        .0;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(anyhow!("marketplace catalog must be a JSON object")),
    }
}

/// Discover and read a marketplace manifest from one of the supported locations under `root`.
///
/// Enforces `FollowSymlinks::No`, `nonblock(true)`, the 256 KiB `MAX_CATALOG_SIZE` cap,
/// dual-manifest rejection, and duplicate-key rejection via `StrictJsonValue`.
pub(crate) fn read_manifest(root: &Path) -> Result<MarketplaceManifest> {
    let dir = open_root_directory(root).map_err(|_| anyhow!("Cannot open marketplace source"))?;
    let mut selected = None;
    for candidate in MANIFEST_CANDIDATES {
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No).nonblock(true);
        match dir.open_with(candidate, &options) {
            Ok(file) => {
                let metadata = file
                    .metadata()
                    .map_err(|_| anyhow!("Cannot read marketplace catalog"))?;
                ensure!(
                    metadata.is_file() && metadata.len() <= MAX_CATALOG_SIZE as u64,
                    "marketplace catalog must be a regular file of at most 256 KiB"
                );
                ensure!(
                    selected.is_none(),
                    "marketplace source contains multiple marketplace catalogs"
                );
                selected = Some((candidate, file));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(anyhow!("Cannot read marketplace catalog")),
        }
    }
    let (path, file) = selected.ok_or_else(|| anyhow!("marketplace catalog not found"))?;
    let mut content = String::new();
    file.take(MAX_CATALOG_SIZE as u64 + 1)
        .read_to_string(&mut content)
        .map_err(|_| anyhow!("Cannot read marketplace catalog as UTF-8"))?;
    ensure!(
        content.len() <= MAX_CATALOG_SIZE,
        "marketplace catalog exceeds 256 KiB"
    );
    let object = parse_manifest_object(&content)?;
    Ok(MarketplaceManifest {
        path: path.to_string(),
        object,
    })
}

/// Extract a local source string from a plugin entry's `source` JSON value.
///
/// Accepts either a JSON string or a single-key object containing `"source"` or `"path"`.
/// Multi-key objects (such as remote descriptors like `{"source":"url","url":...}`) are rejected.
pub(crate) fn extract_plugin_source(value: &Value) -> Option<&str> {
    if let Some(source) = value.as_str() {
        return Some(source);
    }
    // Remote descriptors (e.g. {"source":"url","url":...}) are not local paths.
    let object = value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object
        .get("source")
        .or_else(|| object.get("path"))
        .and_then(Value::as_str)
}

/// Extract a local source string from a marketplace plugin entry object.
///
/// Rejects entries that declare both `"source"` and `"path"`, or neither.
pub(crate) fn extract_entry_local_source(entry: &Map<String, Value>) -> Option<&str> {
    match (entry.get("source"), entry.get("path")) {
        (Some(source), None) => extract_plugin_source(source),
        (None, Some(path)) => path.as_str(),
        _ => None,
    }
}

/// Normalize and validate a relative plugin source path.
///
/// Normalizes `"."` and `"./"` to `"."`, strips a leading `"./"`, and rejects empty paths,
/// leading/trailing whitespace, leading `/` or `~`, backslashes, `:`, `://`, control
/// characters, and empty, `.`, or `..` path components.
pub(crate) fn normalize_relative_source(source: &str) -> Result<String> {
    if matches!(source, "." | "./") {
        return Ok(".".to_owned());
    }
    let normalized = source.strip_prefix("./").unwrap_or(source);
    ensure!(!normalized.is_empty(), "plugin source must not be empty");
    ensure!(
        normalized == normalized.trim()
            && !normalized.starts_with(['/', '~'])
            && !normalized.contains(['\\', ':'])
            && !normalized.chars().any(char::is_control)
            && !normalized
                .split('/')
                .any(|component| matches!(component, "" | "." | "..")),
        "marketplace plugin source must be a safe relative path"
    );
    ensure!(
        !normalized.contains("://"),
        "marketplace plugin source must be a local relative path"
    );
    Ok(normalized.to_string())
}

/// Validate that `path` is a safe relative path without normalizing it.
pub(crate) fn validate_relative_path(path: &str) -> Result<()> {
    normalize_relative_source(path).map(|_| ())
}

/// Check whether `value` is a valid ASCII identifier (`[A-Za-z0-9._-]+`, excluding `.` and `..`).
pub(crate) fn is_valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Validate an ASCII identifier, returning a contextual error on failure.
pub(crate) fn validate_identifier(kind: &str, value: &str) -> Result<()> {
    ensure!(!value.is_empty(), "{kind} must not be empty");
    ensure!(is_valid_identifier(value), "invalid {kind}: {value}");
    Ok(())
}

/// Check whether `value` is a full 40-character hexadecimal Git commit SHA.
pub(crate) fn is_full_commit_sha(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Validate that `value` is a full 40-character hexadecimal Git commit SHA.
pub(crate) fn validate_commit_sha(value: &str, context: &str) -> Result<()> {
    ensure!(
        is_full_commit_sha(value),
        "{context} must be a full 40-character commit SHA"
    );
    Ok(())
}

/// Parse an HTTPS GitHub repository URL (`https://github.com/<owner>/<repository>[.git]`)
/// into validated `(owner, repository)` components.
///
/// Rejects non-HTTPS schemes, non-GitHub hosts, credentials, query strings, fragments,
/// and custom ports without echoing the raw URL in error messages.
pub(crate) fn parse_github_repo_url(source: &str) -> Result<(String, String)> {
    let url =
        Url::parse(source).map_err(|_| anyhow!("source must be an HTTPS GitHub repository URL"))?;
    ensure!(
        url.scheme() == "https" && url.host_str() == Some("github.com"),
        "source must be an HTTPS GitHub repository URL"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.port().is_none(),
        "source must not contain credentials, query, fragment, or a custom port"
    );
    let segments = url
        .path_segments()
        .map(|segments| segments.collect::<Vec<_>>())
        .unwrap_or_default();
    ensure!(
        segments.len() == 2,
        "source must use https://github.com/<owner>/<repository>"
    );
    let owner = segments[0];
    let repository = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
    ensure!(
        is_valid_identifier(owner),
        "invalid GitHub owner in marketplace source"
    );
    ensure!(
        is_valid_identifier(repository),
        "invalid GitHub repository in marketplace source"
    );
    Ok((owner.to_string(), repository.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_manifest_object_rejects_duplicate_keys_and_non_objects() {
        assert!(parse_manifest_object(r#"{"plugins":[],"plugins":[]}"#).is_err());
        assert!(parse_manifest_object(r#"{"plugins":[{"name":"a","name":"b"}]}"#).is_err());
        assert!(parse_manifest_object("[]").is_err());
        assert!(parse_manifest_object(&" ".repeat(MAX_CATALOG_SIZE + 1)).is_err());
        assert!(parse_manifest_object(r#"{"plugins":[]}"#).is_ok());
    }

    #[test]
    fn extract_plugin_source_and_entry_enforce_single_key_and_exclusivity() {
        assert_eq!(extract_plugin_source(&json!("./plugin")), Some("./plugin"));
        assert_eq!(
            extract_plugin_source(&json!({"source": "./plugin"})),
            Some("./plugin")
        );
        assert_eq!(
            extract_plugin_source(&json!({"path": "./plugin"})),
            Some("./plugin")
        );
        assert_eq!(
            extract_plugin_source(&json!({"source": "url", "url": "https://example.com"})),
            None
        );
        assert_eq!(extract_plugin_source(&json!(true)), None);

        let both = json!({"source": "./one", "path": "./two"})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(extract_entry_local_source(&both), None);
    }

    #[test]
    fn normalize_relative_source_normalizes_and_rejects_unsafe_paths() {
        assert_eq!(normalize_relative_source(".").unwrap(), ".");
        assert_eq!(normalize_relative_source("./").unwrap(), ".");
        assert_eq!(
            normalize_relative_source("./plugins/demo").unwrap(),
            "plugins/demo"
        );
        for invalid in [
            "",
            "../outside",
            "/outside",
            "~/outside",
            r"\outside",
            r"C:\outside",
            "https://example.com/plugin",
            "plugins/\nbad",
            " plugins/demo ",
            "plugins//demo",
            "plugins/./demo",
        ] {
            assert!(
                normalize_relative_source(invalid).is_err(),
                "expected invalid path to be rejected: {invalid:?}"
            );
        }
    }

    #[test]
    fn validators_check_identifiers_commits_and_github_urls() {
        assert!(is_valid_identifier("valid_name-1.0"));
        assert!(!is_valid_identifier(""));
        assert!(!is_valid_identifier("."));
        assert!(!is_valid_identifier(".."));
        assert!(!is_valid_identifier("bad/name"));

        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert!(is_full_commit_sha(sha));
        assert!(validate_commit_sha(sha, "Git revision").is_ok());
        assert!(!is_full_commit_sha("short"));
        assert!(!is_full_commit_sha(&"g".repeat(40)));

        assert_eq!(
            parse_github_repo_url("https://github.com/example/repo.git").unwrap(),
            ("example".to_string(), "repo".to_string())
        );
        for invalid in [
            "http://github.com/example/repo",
            "https://gitlab.com/example/repo",
            "https://github.com/example/repo/extra",
            "https://token@github.com/example/repo",
            "https://github.com:8443/example/repo",
            "https://github.com/example/repo?ref=main",
            "https://github.com/example/repo#frag",
        ] {
            let err = parse_github_repo_url(invalid).unwrap_err();
            assert!(!err.to_string().contains("token"));
        }
    }
}
