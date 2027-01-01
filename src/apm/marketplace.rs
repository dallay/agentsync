use crate::diagnostics::open_root_directory;
use anyhow::{Result, anyhow, ensure};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::fs::OpenOptions;
use serde::Deserialize;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use url::Url;

const MAX_CATALOG_SIZE: usize = 256 * 1024;
pub const MARKETPLACE_REPORT_SCHEMA_VERSION: u32 = 1;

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
                let mut object = serde_json::Map::new();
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

/// A validated marketplace catalog projection used by read-only APM discovery.
#[derive(Debug, PartialEq, Eq)]
pub struct Catalog {
    pub name: Option<String>,
    pub publisher: Option<String>,
    pub plugins: Vec<CatalogPlugin>,
}

/// A validated package entry from a marketplace catalog.
#[derive(Debug, PartialEq, Eq)]
pub struct CatalogPlugin {
    pub skills: Option<BTreeSet<String>>,
    pub unsupported: Vec<String>,
    pub name: String,
    pub source: String,
    pub version: Option<String>,
}

/// A versioned result for an explicit, read-only marketplace search.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct MarketplaceSearchReport {
    pub schema_version: u32,
    pub query: String,
    pub source: String,
    pub requested_ref: String,
    pub resolved_revision: String,
    pub warnings: Vec<String>,
    pub results: Vec<MarketplaceSearchResult>,
}

/// A matching package and its provenance in the marketplace source.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct MarketplaceSearchResult {
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub marketplace_path: String,
    pub components: MarketplaceComponentPreview,
}

/// Component groups that are compatible, need approval, or are unsupported.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct MarketplaceComponentPreview {
    pub compatible: Vec<String>,
    pub requires_approval: Vec<String>,
    pub unsupported: Vec<String>,
}

struct ResolvedMarketplaceSource {
    root: PathBuf,
    resolved_revision: String,
    _temp: Option<TempDir>,
}

trait MarketplaceTransport {
    async fn resolve_source(
        &self,
        source: &str,
        requested_ref: &str,
    ) -> Result<ResolvedMarketplaceSource>;
}

struct GitHubMarketplaceTransport;

fn marketplace_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("agentsync-marketplace")
        .timeout(std::time::Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| anyhow!("failed to initialize marketplace client"))
}

async fn fetch(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    accept: Option<&str>,
) -> Result<reqwest::Response> {
    let mut request = client.get(url);
    if let Some(token) = token.filter(|value| !value.is_empty()) {
        request = request.bearer_auth(token);
    }
    if let Some(accept) = accept {
        request = request.header(reqwest::header::ACCEPT, accept);
    }
    let response = request
        .send()
        .await
        .map_err(|_| anyhow!("marketplace source unavailable"))?;
    ensure!(
        !response.status().is_redirection(),
        "marketplace redirects are not supported"
    );
    ensure!(
        response.status().is_success(),
        "marketplace source unavailable (HTTP {})",
        response.status().as_u16()
    );
    Ok(response)
}

impl MarketplaceTransport for GitHubMarketplaceTransport {
    async fn resolve_source(
        &self,
        source: &str,
        requested_ref: &str,
    ) -> Result<ResolvedMarketplaceSource> {
        let repository = source
            .strip_prefix("https://github.com/")
            .ok_or_else(|| anyhow!("invalid marketplace source"))?;
        let client = marketplace_client()?;
        let token = std::env::var("GITHUB_TOKEN").ok();
        let revision = if validate_commit(requested_ref).is_ok() {
            requested_ref.to_ascii_lowercase()
        } else {
            // The SHA media type avoids downloading commit messages and file diffs.
            let endpoint = format!(
                "https://api.github.com/repos/{repository}/commits/{}",
                urlencoding::encode(requested_ref)
            );
            let mut response = fetch(
                &client,
                &endpoint,
                token.as_deref(),
                Some("application/vnd.github.sha"),
            )
            .await?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| anyhow!("failed to read marketplace revision"))?
            {
                ensure!(
                    bytes.len() + chunk.len() <= 64,
                    "invalid marketplace revision"
                );
                bytes.extend_from_slice(&chunk);
            }
            let sha = std::str::from_utf8(&bytes)
                .map_err(|_| anyhow!("invalid marketplace revision"))?
                .trim();
            validate_commit(sha)?;
            sha.to_ascii_lowercase()
        };
        let archive = format!("https://codeload.github.com/{repository}/zip/{revision}");
        let response = fetch(&client, &archive, token.as_deref(), None).await?;
        let temp = crate::skills::install::unpack_marketplace_zip_response(response)
            .await
            .map_err(|_| anyhow!("failed to unpack GitHub marketplace archive"))?;
        Ok(ResolvedMarketplaceSource {
            root: temp.path().to_path_buf(),
            resolved_revision: revision,
            _temp: Some(temp),
        })
    }
}

/// Search a validated marketplace and preview matching packages without installing them.
pub async fn search(
    query: &str,
    source: &str,
    requested_ref: &str,
) -> Result<MarketplaceSearchReport> {
    search_with_transport(query, source, requested_ref, &GitHubMarketplaceTransport).await
}

async fn search_with_transport<T: MarketplaceTransport>(
    query: &str,
    source: &str,
    requested_ref: &str,
    transport: &T,
) -> Result<MarketplaceSearchReport> {
    let query = validate_search_text(query, "query", 256)?;
    let source = validate_source(source)?;
    let requested_ref = validate_search_text(requested_ref, "Git reference", 256)?;
    ensure!(
        !requested_ref.eq_ignore_ascii_case("HEAD"),
        "Git reference HEAD is not allowed"
    );

    let resolved = transport.resolve_source(&source, &requested_ref).await?;
    validate_commit(&resolved.resolved_revision)?;
    let catalog = read_catalog(&resolved.root)?;
    let query_folded = query.to_ascii_lowercase();
    let mut matching_plugins = catalog
        .plugins
        .into_iter()
        .filter(|plugin| plugin.name.to_ascii_lowercase().contains(&query_folded))
        .collect::<Vec<_>>();
    matching_plugins.sort_by_key(|plugin| plugin.name.to_ascii_lowercase());

    let mut results = Vec::with_capacity(matching_plugins.len());
    let mut previews = BTreeMap::new();
    for plugin in matching_plugins {
        let preview = match previews.entry(plugin.source.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                crate::plugins::read_plugin_components(&resolved.root, &plugin.source)
                    .map_err(|_| anyhow!("failed to preview marketplace package components"))?,
            ),
        };
        let compatible: Vec<_> = preview
            .skills
            .iter()
            .filter(|skill| {
                plugin
                    .skills
                    .as_ref()
                    .is_none_or(|names| names.contains(&skill.id))
            })
            .map(|skill| skill.id.clone())
            .collect();
        ensure!(
            plugin
                .skills
                .as_ref()
                .is_none_or(|names| names.len() == compatible.len()),
            "marketplace package references a missing skill"
        );
        let mut unsupported = preview.unsupported_components.clone();
        unsupported.extend(plugin.unsupported);
        unsupported.sort();
        results.push(MarketplaceSearchResult {
            name: plugin.name,
            version: preview.version.clone().or(plugin.version),
            publisher: catalog.publisher.clone(),
            marketplace_path: plugin.source,
            components: MarketplaceComponentPreview {
                compatible,
                requires_approval: preview.mcp_servers.keys().cloned().collect(),
                unsupported,
            },
        });
    }

    let warnings = if catalog.publisher.is_none() {
        vec!["Marketplace catalog did not declare a publisher.".to_string()]
    } else {
        Vec::new()
    };
    Ok(MarketplaceSearchReport {
        schema_version: MARKETPLACE_REPORT_SCHEMA_VERSION,
        query,
        source,
        requested_ref,
        resolved_revision: resolved.resolved_revision,
        warnings,
        results,
    })
}

/// Render a search report as stable, human-readable text.
pub fn render_text(report: &MarketplaceSearchReport) -> String {
    use std::fmt::Write as _;

    let mut output = String::new();
    let _ = writeln!(output, "Marketplace search: {}", report.query);
    let _ = writeln!(output, "Source: {}", report.source);
    let _ = writeln!(output, "Requested ref: {}", report.requested_ref);
    let _ = writeln!(output, "Resolved revision: {}", report.resolved_revision);
    for warning in &report.warnings {
        let _ = writeln!(output, "Warning: {warning}");
    }
    if report.results.is_empty() {
        let _ = writeln!(output, "No matching marketplace packages found.");
        return output;
    }
    for result in &report.results {
        let _ = writeln!(output, "\n{}", result.name);
        let _ = writeln!(
            output,
            "  Version: {}",
            result.version.as_deref().unwrap_or("not provided")
        );
        let _ = writeln!(
            output,
            "  Publisher: {}",
            result.publisher.as_deref().unwrap_or("not provided")
        );
        let _ = writeln!(output, "  Path: {}", result.marketplace_path);
        let _ = writeln!(
            output,
            "  Compatible: {}",
            display_component_names(&result.components.compatible)
        );
        let _ = writeln!(
            output,
            "  Approval required: {}",
            display_component_names(&result.components.requires_approval)
        );
        let _ = writeln!(
            output,
            "  Unsupported: {}",
            display_component_names(&result.components.unsupported)
        );
    }
    output
}

fn display_component_names(components: &[String]) -> String {
    if components.is_empty() {
        "none".to_string()
    } else {
        components.join(", ")
    }
}

fn validate_search_text(value: &str, field: &str, max_length: usize) -> Result<String> {
    ensure!(
        !value.trim().is_empty()
            && value == value.trim()
            && value.len() <= max_length
            && !value.chars().any(char::is_control),
        "{field} must be a non-empty value of at most {max_length} bytes"
    );
    Ok(value.to_string())
}

fn validate_source(source: &str) -> Result<String> {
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
    let owner = validate_source_identifier(segments[0], "GitHub owner")?;
    let repository = validate_source_identifier(
        segments[1].strip_suffix(".git").unwrap_or(segments[1]),
        "GitHub repository",
    )?;
    Ok(format!("https://github.com/{owner}/{repository}"))
}

fn validate_source_identifier(value: &str, field: &str) -> Result<String> {
    ensure!(
        !value.is_empty()
            && value != "."
            && value != ".."
            && value.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
            }),
        "invalid {field} in marketplace source"
    );
    Ok(value.to_string())
}

fn validate_commit(commit: &str) -> Result<()> {
    ensure!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "resolved Git revision must be a full 40-character commit SHA"
    );
    Ok(())
}

/// Read a catalog from one supported marketplace manifest location.
pub fn read_catalog(root: &Path) -> Result<Catalog> {
    let dir = open_root_directory(root).map_err(|_| anyhow!("Cannot open marketplace source"))?;
    let candidates = [
        ".agents/plugins/marketplace.json",
        ".claude-plugin/marketplace.json",
    ];
    let mut selected = None;
    for candidate in candidates {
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
                selected = Some(file);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(anyhow!("Cannot read marketplace catalog")),
        }
    }
    let file = selected.ok_or_else(|| anyhow!("marketplace catalog not found"))?;
    let mut content = String::new();
    file.take(MAX_CATALOG_SIZE as u64 + 1)
        .read_to_string(&mut content)
        .map_err(|_| anyhow!("Cannot read marketplace catalog as UTF-8"))?;
    ensure!(
        content.len() <= MAX_CATALOG_SIZE,
        "marketplace catalog exceeds 256 KiB"
    );
    parse_catalog(&content)
}

/// Parse and validate a marketplace catalog without reading package files.
pub fn parse_catalog(content: &str) -> Result<Catalog> {
    ensure!(
        content.len() <= MAX_CATALOG_SIZE,
        "marketplace catalog is too large"
    );
    let value = serde_json::from_str::<StrictJsonValue>(content)
        .map_err(|_| anyhow::anyhow!("invalid marketplace catalog JSON"))?
        .0;
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("marketplace catalog must be a JSON object"))?;

    let name = object
        .get("name")
        .map(|value| validated_identifier(value, "marketplace name"))
        .transpose()?;
    let publisher = object
        .get("owner")
        .map(|owner| {
            let owner = owner
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("marketplace owner must be an object"))?;
            required_text(owner.get("name"), "marketplace owner name")
        })
        .transpose()?;
    ensure!(
        object
            .get("metadata")
            .and_then(Value::as_object)
            .is_none_or(|metadata| !metadata.contains_key("pluginRoot")),
        "marketplace metadata.pluginRoot is not supported"
    );
    let plugins = object
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("marketplace catalog must contain a plugins array"))?;

    let mut names = BTreeSet::new();
    let mut parsed_plugins = Vec::with_capacity(plugins.len());
    for (index, plugin) in plugins.iter().enumerate() {
        let plugin = plugin
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("marketplace plugin entry {index} must be an object"))?;
        let plugin_name = validated_identifier(
            plugin
                .get("name")
                .ok_or_else(|| anyhow::anyhow!("marketplace plugin entry {index} has no name"))?,
            "plugin name",
        )?;
        ensure!(
            names.insert(plugin_name.to_ascii_lowercase()),
            "marketplace contains duplicate plugin names"
        );

        let source_value = match (plugin.get("source"), plugin.get("path")) {
            (Some(source), None) => plugin_source_value(source),
            (None, path) => path,
            _ => None,
        }
        .ok_or_else(|| anyhow::anyhow!("marketplace plugin entry {index} has no local source"))?;
        let source = required_text(Some(source_value), "plugin source")?;
        let source = normalize_relative_source(&source)?;
        let version = match plugin.get("version") {
            Some(value) => {
                let version = required_text(Some(value), "plugin version")?;
                semver::Version::parse(&version).map_err(|_| {
                    anyhow::anyhow!("marketplace plugin version must be valid SemVer")
                })?;
                Some(version)
            }
            None => None,
        };

        let skills = plugin.get("skills").map(parse_skill_paths).transpose()?;
        let unsupported = [
            "agents",
            "commands",
            "hooks",
            "lspServers",
            "mcpServers",
            "apps",
        ]
        .into_iter()
        .filter(|key| plugin.contains_key(*key))
        .map(|key| format!("marketplace.json:{key}"))
        .collect();
        parsed_plugins.push(CatalogPlugin {
            skills,
            unsupported,
            name: plugin_name,
            source,
            version,
        });
    }

    Ok(Catalog {
        name,
        publisher,
        plugins: parsed_plugins,
    })
}

fn parse_skill_paths(value: &Value) -> Result<BTreeSet<String>> {
    let paths = value
        .as_array()
        .ok_or_else(|| anyhow!("skills must be an array"))?;
    let mut names = BTreeSet::new();
    for path in paths {
        let path = required_text(Some(path), "skill path")?;
        let name = path
            .strip_prefix("./")
            .unwrap_or(&path)
            .strip_prefix("skills/")
            .ok_or_else(|| anyhow!("expected a local skills/<name> path"))?;
        let name = validated_identifier(&Value::String(name.to_owned()), "skill name")?;
        ensure!(names.insert(name), "duplicate marketplace skill path");
    }
    Ok(names)
}

fn plugin_source_value(value: &Value) -> Option<&Value> {
    if value.is_string() {
        return Some(value);
    }
    // Remote descriptors (e.g. {"source":"url","url":...}) are not paths.
    let object = value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object.get("source").or_else(|| object.get("path"))
}

fn required_text(value: Option<&Value>, field: &str) -> Result<String> {
    let text = value
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty() && *text == text.trim())
        .ok_or_else(|| anyhow::anyhow!("{field} must be a non-empty string"))?;
    ensure!(
        !text.chars().any(char::is_control),
        "{field} must not contain control characters"
    );
    Ok(text.to_string())
}

fn validated_identifier(value: &Value, field: &str) -> Result<String> {
    let text = required_text(Some(value), field)?;
    ensure!(
        text.chars()
            .all(|character| character.is_ascii_alphanumeric()
                || matches!(character, '-' | '_' | '.'))
            && text != "."
            && text != "..",
        "{field} contains unsupported characters"
    );
    Ok(text)
}

fn normalize_relative_source(source: &str) -> Result<String> {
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

#[cfg(test)]
mod tests {
    use super::{
        MAX_CATALOG_SIZE, MarketplaceTransport, ResolvedMarketplaceSource, parse_catalog,
        read_catalog, search_with_transport,
    };
    use anyhow::{Result, anyhow};
    use std::{fs, path::PathBuf};
    use tempfile::TempDir;

    struct FixtureTransport {
        root: PathBuf,
    }

    impl MarketplaceTransport for FixtureTransport {
        async fn resolve_source(
            &self,
            source: &str,
            requested_ref: &str,
        ) -> Result<ResolvedMarketplaceSource> {
            assert_eq!(source, "https://github.com/example/plugin-marketplace");
            assert_eq!(requested_ref, "main");
            Ok(ResolvedMarketplaceSource {
                root: self.root.clone(),
                resolved_revision: "0123456789abcdef0123456789abcdef01234567".to_string(),
                _temp: None,
            })
        }
    }

    struct FailingTransport;

    impl MarketplaceTransport for FailingTransport {
        async fn resolve_source(
            &self,
            _source: &str,
            _requested_ref: &str,
        ) -> Result<ResolvedMarketplaceSource> {
            Err(anyhow!("simulated network failure"))
        }
    }

    #[test]
    fn parses_existing_catalog_fixture_without_inventing_publisher() {
        let content = include_str!(
            "../../tests/fixtures/plugin-marketplace/.agents/plugins/marketplace.json"
        );

        let catalog = parse_catalog(content).unwrap();

        assert_eq!(catalog.name.as_deref(), Some("internal"));
        assert_eq!(catalog.publisher, None);
        assert_eq!(catalog.plugins.len(), 2);
        assert_eq!(catalog.plugins[0].name, "engineering");
        assert_eq!(catalog.plugins[0].source, "plugins/engineering");
        assert_eq!(catalog.plugins[0].version.as_deref(), Some("1.2.3"));
    }

    #[test]
    fn reads_catalog_from_claude_plugin_manifest_location() {
        let root = TempDir::new().unwrap();
        let manifest_dir = root.path().join(".claude-plugin");
        fs::create_dir_all(&manifest_dir).unwrap();
        fs::write(manifest_dir.join("marketplace.json"), r#"{"plugins":[]}"#).unwrap();

        let catalog = read_catalog(root.path()).unwrap();

        assert!(catalog.plugins.is_empty());
        assert_eq!(catalog.name, None);
    }

    #[test]
    fn reads_catalog_from_agents_plugin_manifest_location() {
        let root = TempDir::new().unwrap();
        let manifest_dir = root.path().join(".agents/plugins");
        fs::create_dir_all(&manifest_dir).unwrap();
        fs::write(
            manifest_dir.join("marketplace.json"),
            include_str!(
                "../../tests/fixtures/plugin-marketplace/.agents/plugins/marketplace.json"
            ),
        )
        .unwrap();

        let catalog = read_catalog(root.path()).unwrap();

        assert_eq!(catalog.plugins.len(), 2);
        assert_eq!(catalog.plugins[0].name, "engineering");
    }

    #[test]
    fn rejects_multiple_catalog_manifest_locations() {
        let root = TempDir::new().unwrap();
        for manifest_dir in [".agents/plugins", ".claude-plugin"] {
            let manifest_dir = root.path().join(manifest_dir);
            fs::create_dir_all(&manifest_dir).unwrap();
            fs::write(manifest_dir.join("marketplace.json"), r#"{"plugins":[]}"#).unwrap();
        }

        let error = read_catalog(root.path()).unwrap_err();

        assert!(error.to_string().contains("multiple marketplace catalogs"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_catalog_manifest_under_symlinked_parent_directory() {
        let root = TempDir::new().unwrap();
        let external = TempDir::new().unwrap();
        let external_plugins = external.path().join("plugins");
        fs::create_dir_all(&external_plugins).unwrap();
        fs::write(
            external_plugins.join("marketplace.json"),
            r#"{"plugins":[]}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(external.path(), root.path().join(".agents")).unwrap();

        assert!(read_catalog(root.path()).is_err());
    }

    #[test]
    fn refuses_oversized_catalog_manifest() {
        let root = TempDir::new().unwrap();
        let manifest_dir = root.path().join(".claude-plugin");
        fs::create_dir_all(&manifest_dir).unwrap();
        fs::write(
            manifest_dir.join("marketplace.json"),
            vec![b' '; MAX_CATALOG_SIZE + 1],
        )
        .unwrap();

        assert!(read_catalog(root.path()).is_err());
    }

    #[test]
    fn rejects_plugin_names_that_are_case_insensitively_ambiguous() {
        let content = r#"{"plugins":[{"name":"Toolkit","source":"./one"},{"name":"toolkit","source":"./two"}]}"#;

        assert!(parse_catalog(content).is_err());
    }

    #[test]
    fn preserves_catalog_publisher_and_validates_catalog_entries() {
        let content = r#"{"name":"tools","owner":{"name":"Example Publisher"},"plugins":[{"name":"Toolkit","source":{"source":"./plugins/toolkit"},"version":"1.2.3"}]}"#;

        let catalog = parse_catalog(content).unwrap();

        assert_eq!(catalog.publisher.as_deref(), Some("Example Publisher"));
        assert_eq!(catalog.plugins[0].source, "plugins/toolkit");
        assert_eq!(catalog.plugins[0].version.as_deref(), Some("1.2.3"));
    }

    #[test]
    fn rejects_malformed_ambiguous_and_unsafe_catalogs() {
        let invalid_catalogs = [
            "{",
            "[]",
            r#"{"name":"tools"}"#,
            r#"{"plugins":[{"name":"remote","source":{"source":"url","url":"https://example.com"}}]}"#,
            r#"{"plugins":[{"name":"bad","source":"./","skills":["./skills/../outside"]}]}"#,
            r#"{"plugins":[{"name":"bad","source":"./one","path":"./two"}]}"#,
            r#"{"name":"bad/name","plugins":[]}"#,
            r#"{"owner":{"email":"publisher@example.com"},"plugins":[]}"#,
            r#"{"plugins":[{"name":"toolkit","source":"../outside"}]}"#,
            r#"{"plugins":[{"name":"toolkit","source":"/outside"}]}"#,
            r#"{"plugins":[{"name":"toolkit","source":"https://github.com/example/toolkit"}]}"#,
            r#"{"plugins":[{"name":"toolkit","source":"./toolkit","version":"latest"}]}"#,
            r#"{"plugins":[{"name":"toolkit","source":"./one"},{"name":"toolkit","source":"./two"}]}"#,
        ];

        for content in invalid_catalogs {
            assert!(
                parse_catalog(content).is_err(),
                "accepted invalid catalog: {content}"
            );
        }
    }

    #[test]
    fn rejects_catalog_plugin_root() {
        let content = r#"{"metadata":{"pluginRoot":"./plugins"},"plugins":[
            {"name":"formatter","source":"formatter"}
        ]}"#;

        let error = parse_catalog(content).unwrap_err();
        assert_eq!(
            error.to_string(),
            "marketplace metadata.pluginRoot is not supported"
        );
    }

    #[test]
    fn rejects_duplicate_json_object_keys() {
        for content in [
            r#"{"plugins":[],"plugins":[{"name":"toolkit","source":"./toolkit"}]}"#,
            r#"{"plugins":[{"name":"first","name":"second","source":"./toolkit"}]}"#,
        ] {
            assert!(parse_catalog(content).is_err());
        }
    }

    #[test]
    fn shared_root_packages_only_preview_declared_skills() {
        let root = TempDir::new().unwrap();
        let manifest = root.path().join(".claude-plugin");
        fs::create_dir(&manifest).unwrap();
        fs::write(
            manifest.join("marketplace.json"),
            r#"{"owner":{"name":"Example"},"plugins":[
            {"name":"Tools-B","source":"./","skills":["./skills/b"],"hooks":{}},
            {"name":"tools-a","source":"./","skills":["./skills/a"]},
            {"name":"missing","source":"./","skills":["./skills/absent"]}
        ]}"#,
        )
        .unwrap();
        for name in ["a", "b"] {
            let skill = root.path().join("skills").join(name);
            fs::create_dir_all(&skill).unwrap();
            fs::write(skill.join("SKILL.md"), "fixture").unwrap();
        }
        let transport = FixtureTransport {
            root: root.path().to_owned(),
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let search = |query| {
            runtime.block_on(search_with_transport(
                query,
                "https://github.com/example/plugin-marketplace",
                "main",
                &transport,
            ))
        };
        let report = search("TOOLS").unwrap();
        assert_eq!(report.results.len(), 2);
        assert_eq!(report.results[0].publisher.as_deref(), Some("Example"));
        assert_eq!(report.results[0].components.compatible, ["a"]);
        assert_eq!(report.results[1].components.compatible, ["b"]);
        assert_eq!(
            report.results[1].components.unsupported,
            ["marketplace.json:hooks"]
        );
        assert!(search("missing").is_err());
    }

    #[test]
    fn marketplace_redirect_is_rejected_before_fetching_another_source() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            assert!(stream.read(&mut buf).unwrap() > 0);
            stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /another-source\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let error = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(super::fetch(
                &super::marketplace_client().unwrap(),
                &format!("http://{address}"),
                None,
                None,
            ))
            .unwrap_err();
        worker.join().unwrap();
        assert!(error.to_string().contains("redirects"));
    }

    #[test]
    fn search_previews_matching_components_without_installing_them() {
        let transport = FixtureTransport {
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/plugin-marketplace"),
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();

        let report = runtime
            .block_on(search_with_transport(
                "engineering",
                "https://github.com/example/plugin-marketplace",
                "main",
                &transport,
            ))
            .unwrap();

        assert_eq!(report.schema_version, 1);
        assert_eq!(
            report.resolved_revision,
            "0123456789abcdef0123456789abcdef01234567"
        );
        assert_eq!(report.results.len(), 1);
        assert_eq!(report.results[0].name, "engineering");
        assert_eq!(report.results[0].version.as_deref(), Some("1.2.3"));
        assert_eq!(report.results[0].publisher, None);
        assert!(
            report.results[0]
                .components
                .compatible
                .contains(&"review".to_string())
        );
        assert!(
            report.results[0]
                .components
                .requires_approval
                .contains(&"safe-fixture".to_string())
        );
        assert!(report.results[0].components.unsupported.is_empty());
        let text = super::render_text(&report);
        assert!(text.contains("Compatible: review"));
        assert!(text.contains("Approval required: safe-fixture"));
    }

    #[tokio::test]
    async fn search_reports_package_lsp_and_prefers_package_versions() {
        let root = TempDir::new().unwrap();
        let catalog = root.path().join(".claude-plugin");
        fs::create_dir(&catalog).unwrap();
        fs::write(
            catalog.join("marketplace.json"),
            r#"{"plugins":[
                {"name":"tool-file","source":"./file","version":"1.0.0"},
                {"name":"tool-manifest","source":"./manifest","version":"2.0.0"},
                {"name":"tool-manifest-no-fallback","source":"./manifest"}
            ]}"#,
        )
        .unwrap();
        let file_package = root.path().join("file");
        fs::create_dir(&file_package).unwrap();
        fs::write(
            file_package.join(".lsp.json"),
            r#"{"rust":{"command":"rust-analyzer"}}"#,
        )
        .unwrap();
        let manifest_dir = root.path().join("manifest/.claude-plugin");
        fs::create_dir_all(&manifest_dir).unwrap();
        fs::write(
            manifest_dir.join("plugin.json"),
            r#"{"version":"3.0.0","lspServers":{"rust":{"command":"rust-analyzer"}}}"#,
        )
        .unwrap();

        let report = search_with_transport(
            "tool",
            "https://github.com/example/plugin-marketplace",
            "main",
            &FixtureTransport {
                root: root.path().to_owned(),
            },
        )
        .await
        .unwrap();

        let expected = [
            ("tool-file", "1.0.0", ".lsp.json"),
            ("tool-manifest", "3.0.0", "plugin.json:lspServers"),
            (
                "tool-manifest-no-fallback",
                "3.0.0",
                "plugin.json:lspServers",
            ),
        ];
        assert_eq!(report.results.len(), expected.len());
        for (result, (name, version, lsp)) in report.results.iter().zip(expected) {
            assert_eq!(result.name, name);
            assert_eq!(result.version.as_deref(), Some(version));
            assert_eq!(result.components.unsupported, [lsp]);
        }
    }

    #[test]
    fn search_reports_unsupported_components_and_empty_matches() {
        let transport = FixtureTransport {
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/plugin-marketplace"),
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let unsupported = runtime
            .block_on(search_with_transport(
                "unsafe",
                "https://github.com/example/plugin-marketplace",
                "main",
                &transport,
            ))
            .unwrap();
        assert_eq!(unsupported.results.len(), 1);
        assert!(
            unsupported.results[0]
                .components
                .unsupported
                .contains(&"hooks".to_string())
        );

        let no_matches = runtime
            .block_on(search_with_transport(
                "not-found",
                "https://github.com/example/plugin-marketplace",
                "main",
                &transport,
            ))
            .unwrap();
        assert!(no_matches.results.is_empty());
        assert_eq!(no_matches.warnings.len(), 1);
    }

    #[test]
    fn search_rejects_sources_with_credentials_and_head_before_transport() {
        let transport = FixtureTransport {
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/plugin-marketplace"),
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();

        let source_error = runtime
            .block_on(search_with_transport(
                "engineering",
                "https://secret-token@github.com/example/plugin-marketplace",
                "main",
                &transport,
            ))
            .unwrap_err();
        assert!(!source_error.to_string().contains("secret-token"));

        let ref_error = runtime
            .block_on(search_with_transport(
                "engineering",
                "https://github.com/example/plugin-marketplace",
                "HEAD",
                &transport,
            ))
            .unwrap_err();
        assert!(ref_error.to_string().contains("HEAD"));
    }

    #[test]
    fn search_returns_no_partial_report_when_transport_resolution_fails() {
        let runtime = tokio::runtime::Runtime::new().unwrap();

        let error = runtime
            .block_on(search_with_transport(
                "engineering",
                "https://github.com/example/plugin-marketplace",
                "main",
                &FailingTransport,
            ))
            .unwrap_err();

        assert_eq!(error.to_string(), "simulated network failure");
    }
}
