//! Nested-glob discovery and destination-template implementation.

use anyhow::Result;
use colored::Colorize;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use walkdir::WalkDir;

use super::timing::SpanKind;
use super::{Linker, NestedGlobKey, NestedGlobMatches, ResolvedSource, SyncOptions, SyncResult};

pub(super) struct NestedGlobWalkError {
    pub path: Option<PathBuf>,
    pub message: String,
}

impl From<walkdir::Error> for NestedGlobWalkError {
    fn from(error: walkdir::Error) -> Self {
        Self {
            path: error.path().map(Path::to_path_buf),
            message: error.to_string(),
        }
    }
}

pub(super) trait NestedGlobWalkIterator {
    fn next_entry(&mut self)
    -> Option<std::result::Result<walkdir::DirEntry, NestedGlobWalkError>>;
    fn skip_current_dir(&mut self);
}

struct WalkDirIterator(walkdir::IntoIter);

impl NestedGlobWalkIterator for WalkDirIterator {
    fn next_entry(
        &mut self,
    ) -> Option<std::result::Result<walkdir::DirEntry, NestedGlobWalkError>> {
        self.0
            .next()
            .map(|entry| entry.map_err(NestedGlobWalkError::from))
    }

    fn skip_current_dir(&mut self) {
        self.0.skip_current_dir();
    }
}

impl Linker {
    #[cfg(test)]
    pub(super) fn set_nested_glob_walk_override_for_tests(
        &self,
        iterator: Box<dyn NestedGlobWalkIterator>,
    ) {
        *self.nested_glob_walk_override.borrow_mut() = Some(iterator);
    }

    /// Expand a destination template for a single discovered file.
    ///
    /// Replaces the following placeholders:
    /// * `{relative_path}` – parent directory of the matched file relative to
    ///   the search root (e.g. `clients/agent-runtime`).  When the file is
    ///   directly inside the search root, this is `.` (current directory).
    /// * `{file_name}` – the file's name (e.g. `AGENTS.md`)
    /// * `{stem}` – the file name without its extension (e.g. `AGENTS`)
    /// * `{ext}` – the file's extension without the dot (e.g. `md`)
    pub(super) fn expand_destination_template(
        template: &str,
        rel_path: &Path, // path of the discovered file relative to search root
    ) -> String {
        // Optimization: use Cow<str> from to_string_lossy() to avoid heap allocations
        // for valid UTF-8 paths.
        let file_name = rel_path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();

        let stem = rel_path
            .file_stem()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();

        let ext = rel_path
            .extension()
            .map(|e| e.to_string_lossy())
            .unwrap_or_default();

        // Use "." for files directly inside the search root so that
        // templates like "{relative_path}/CLAUDE.md" produce a valid relative
        // path ("./CLAUDE.md") rather than an absolute path ("/CLAUDE.md").
        let dir = rel_path
            .parent()
            .map(|p| {
                let s = p.to_string_lossy();
                if s.is_empty() {
                    std::borrow::Cow::Borrowed(".")
                } else {
                    s
                }
            })
            .unwrap_or(std::borrow::Cow::Borrowed("."));

        // Performance Optimization: single-pass expansion with String::with_capacity
        // to eliminate O(N) heap allocations from multiple .replace() calls.
        let mut result = String::with_capacity(template.len() + dir.len() + file_name.len());
        let mut remaining = template;

        while let Some(start_idx) = remaining.find('{') {
            result.push_str(&remaining[..start_idx]);
            let after_brace = &remaining[start_idx..];

            if let Some(end_idx) = after_brace.find('}') {
                let placeholder = &after_brace[..end_idx + 1];
                match placeholder {
                    "{relative_path}" => result.push_str(&dir),
                    "{file_name}" => result.push_str(&file_name),
                    "{stem}" => result.push_str(&stem),
                    "{ext}" => result.push_str(&ext),
                    _ => result.push_str(placeholder),
                }
                remaining = &after_brace[end_idx + 1..];
            } else {
                result.push('{');
                remaining = &after_brace[1..];
            }
        }
        result.push_str(remaining);
        result
    }

    /// Process a `NestedGlob` target: discover matching files and dispatch the
    /// existing symlink operation for each expanded destination.
    ///
    /// The per-match `create_symlink` call remains here because discovery and
    /// destination expansion are already coupled to that existing dispatch in
    /// the monolith. Overall sync/apply orchestration remains in `mod.rs` for
    /// the following stacked layer.
    pub(super) fn process_nested_glob(
        &self,
        agent_name: &str,
        search_root: &Path,
        glob_pattern: &str,
        excludes: &[String],
        dest_template: &str,
        options: &SyncOptions,
    ) -> Result<SyncResult> {
        let mut result = SyncResult::default();

        if !search_root.exists() || !search_root.is_dir() {
            println!(
                "  {} Search root does not exist: {}",
                "!".yellow(),
                search_root.display()
            );
            result.skipped += 1;
            return Ok(result);
        }

        let matches = self.get_nested_glob_matches(search_root, glob_pattern, excludes, options)?;

        let mut prepared_items = Vec::with_capacity(matches.len());
        for (full_path, rel_path) in matches.iter() {
            let dest_str = Self::expand_destination_template(dest_template, rel_path);
            if dest_str.is_empty() {
                if options.verbose {
                    println!(
                        "  {} Destination template produced empty path for: {}",
                        "!".yellow(),
                        full_path.display()
                    );
                }
                result.skipped += 1;
                continue;
            }

            let dest = match self.ensure_safe_destination(&dest_str) {
                Ok(dest) => dest,
                Err(err) => {
                    if options.verbose {
                        println!(
                            "  {} Skipping nested-glob destination {}: {}",
                            "!".yellow(),
                            dest_str,
                            err
                        );
                    }
                    result.skipped += 1;
                    continue;
                }
            };

            let resolved = ResolvedSource {
                path: full_path.to_path_buf(),
                exists: true,
            };
            prepared_items.push((resolved, dest));
        }

        if !options.dry_run && self.managed_symlink_tracking_enabled {
            let mut batch = Vec::with_capacity(prepared_items.len());
            for (resolved, dest) in &prepared_items {
                let relative_source = self.relative_path(dest, &resolved.path, false)?;
                batch.push((dest.as_path(), relative_source));
            }
            self.prepare_managed_symlinks_batch(agent_name, &batch, options)?;
        }

        for (resolved, dest) in &prepared_items {
            let item_result = self.create_symlink(agent_name, resolved, dest, options)?;
            result.created += item_result.created;
            result.updated += item_result.updated;
            result.skipped += item_result.skipped;
        }

        Ok(result)
    }

    /// Internal helper to get cached nested-glob discovery results.
    pub(super) fn get_nested_glob_matches(
        &self,
        search_root: &Path,
        glob_pattern: &str,
        excludes: &[String],
        options: &SyncOptions,
    ) -> Result<NestedGlobMatches> {
        self.get_nested_glob_matches_with_status(search_root, glob_pattern, excludes, options)
            .map(|(matches, _)| matches)
    }

    pub(super) fn get_nested_glob_matches_with_status(
        &self,
        search_root: &Path,
        glob_pattern: &str,
        excludes: &[String],
        options: &SyncOptions,
    ) -> Result<(NestedGlobMatches, bool)> {
        let _span = self.timing_span(SpanKind::Discovery);
        let key: NestedGlobKey = (
            search_root.to_path_buf(),
            glob_pattern.to_string(),
            excludes.to_vec(),
        );

        {
            let cache = self.glob_cache.borrow();
            if let Some((cached, complete)) = cache.get(&key) {
                return Ok((Rc::clone(cached), *complete));
            }
        }

        let mut found = Vec::new();
        let complete = self.for_each_nested_glob_match(
            search_root,
            glob_pattern,
            excludes,
            options,
            |full_path, rel_path| {
                found.push((full_path.to_path_buf(), rel_path.to_path_buf()));
                Ok(())
            },
        )?;
        let rc_found = Rc::new(found);
        self.glob_cache
            .borrow_mut()
            .insert(key, (Rc::clone(&rc_found), complete));
        Ok((rc_found, complete))
    }

    fn for_each_nested_glob_match<F>(
        &self,
        search_root: &Path,
        glob_pattern: &str,
        excludes: &[String],
        options: &SyncOptions,
        mut on_match: F,
    ) -> Result<bool>
    where
        F: FnMut(&Path, &Path) -> Result<()>,
    {
        // Optimization: Pre-split patterns once to avoid redundant allocations in the walk loop.
        let split_pattern: Vec<&str> = glob_pattern.split('/').collect();
        let split_excludes: Vec<Vec<&str>> =
            excludes.iter().map(|e| e.split('/').collect()).collect();

        #[cfg(test)]
        let test_iterator = self.nested_glob_walk_override.borrow_mut().take();
        #[cfg(test)]
        let mut it: Box<dyn NestedGlobWalkIterator> = test_iterator.unwrap_or_else(|| {
            Box::new(WalkDirIterator(
                WalkDir::new(search_root)
                    .follow_links(false)
                    .sort_by_file_name()
                    .into_iter(),
            ))
        });
        #[cfg(not(test))]
        let mut it: Box<dyn NestedGlobWalkIterator> = Box::new(WalkDirIterator(
            WalkDir::new(search_root)
                .follow_links(false)
                .sort_by_file_name()
                .into_iter(),
        ));

        let mut complete = true;
        while let Some(entry) = it.next_entry() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    complete = false;
                    if options.verbose {
                        let path = err
                            .path
                            .as_deref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "<unknown path>".to_string());
                        println!(
                            "  {} WalkDir error while traversing {}: {}",
                            "!".yellow(),
                            path,
                            err.message
                        );
                    }
                    tracing::debug!(error = %err.message, path = ?err.path, "WalkDir entry skipped during nested-glob traversal");
                    continue;
                }
            };

            let full_path = entry.path();
            let rel_path = match full_path.strip_prefix(search_root) {
                Ok(path) => path,
                Err(_) => continue,
            };

            // Performance: generating a platform-agnostic relative path for glob matching.
            // On Unix, this is zero-allocation (Cow::Borrowed).
            // On Windows, it performs exactly one allocation for the backslash replacement.
            let rel_os_str = rel_path.to_string_lossy();
            let rel_str = if std::path::MAIN_SEPARATOR == '/' {
                rel_os_str
            } else {
                std::borrow::Cow::Owned(rel_os_str.replace(std::path::MAIN_SEPARATOR, "/"))
            };

            if rel_str.is_empty() {
                continue;
            }

            let path_it = rel_str.split('/');
            if let Some(idx) = split_excludes
                .iter()
                .position(|exclude_parts| path_glob_match_iter(path_it.clone(), exclude_parts))
            {
                let matched_exclude = &excludes[idx];
                if options.verbose {
                    println!(
                        "  {} Excluded by '{}': {}",
                        "○".yellow(),
                        matched_exclude,
                        full_path.display()
                    );
                }

                if entry.file_type().is_dir() {
                    it.skip_current_dir();
                }
                continue;
            }

            if !entry.file_type().is_file() {
                continue;
            }

            if !path_glob_match_iter(path_it, &split_pattern) {
                continue;
            }

            on_match(full_path, rel_path)?;
        }

        Ok(complete)
    }
}

/// Simple glob pattern matching for path segments (supports `*` and `?`).
///
/// This remains the shared filename matcher used by both nested-glob discovery
/// and symlink-contents filtering.
pub(super) fn matches_pattern(name: &str, pattern: &str) -> bool {
    let mut name_it = name.chars();
    let mut pattern_it = pattern.chars();

    let mut star_p_it = None;
    let mut star_n_it = None;

    loop {
        let s_char = name_it.clone().next();
        let p_char = pattern_it.clone().next();

        match (s_char, p_char) {
            (Some(s), Some(p)) if p == s || p == '?' => {
                name_it.next();
                pattern_it.next();
            }
            (_, Some('*')) => {
                pattern_it.next();
                star_p_it = Some(pattern_it.clone());
                star_n_it = Some(name_it.clone());
            }
            (Some(_), _) => {
                if let (Some(star_p), Some(star_n)) = (star_p_it.as_mut(), star_n_it.as_mut()) {
                    if star_n.next().is_none() {
                        return false;
                    }
                    name_it = star_n.clone();
                    pattern_it = star_p.clone();
                } else {
                    return false;
                }
            }
            (None, _) => return pattern_it.all(|c| c == '*'),
        }
    }
}

/// Path-aware glob matching that supports the `**` double-star wildcard.
///
/// The `path` argument must use `/` as the path separator.
#[cfg(test)]
pub(super) fn matches_path_glob(path: &str, pattern: &str) -> bool {
    let pattern_parts: Vec<&str> = pattern.split('/').collect();
    path_glob_match_iter(path.split('/'), &pattern_parts)
}

/// Core path-aware glob matching logic using iterators to avoid allocations.
pub(super) fn path_glob_match_iter<'a, I>(mut path_it: I, pattern: &[&str]) -> bool
where
    I: Iterator<Item = &'a str> + Clone,
{
    let mut pat_idx = 0;
    let mut backtrack_path_it: Option<I> = None;
    let mut backtrack_pat_idx = None;

    loop {
        let mut path_it_peek = path_it.clone();
        match path_it_peek.next() {
            Some(s) => {
                if !try_match_segment(
                    s,
                    &mut path_it,
                    pattern,
                    &mut pat_idx,
                    &mut backtrack_path_it,
                    &mut backtrack_pat_idx,
                ) {
                    return false;
                }
            }
            None => {
                while pat_idx < pattern.len() && pattern[pat_idx] == "**" {
                    pat_idx += 1;
                }
                return pat_idx == pattern.len();
            }
        }
    }
}

/// Process a single path segment against the current pattern state.
fn try_match_segment<'a, I>(
    segment: &str,
    path_it: &mut I,
    pattern: &[&str],
    pat_idx: &mut usize,
    backtrack_path_it: &mut Option<I>,
    backtrack_pat_idx: &mut Option<usize>,
) -> bool
where
    I: Iterator<Item = &'a str> + Clone,
{
    if *pat_idx < pattern.len() && pattern[*pat_idx] == "**" {
        // ** matches zero or more segments
        *backtrack_pat_idx = Some(*pat_idx);
        *backtrack_path_it = Some(path_it.clone());
        *pat_idx += 1;
    } else if *pat_idx < pattern.len() && matches_pattern(segment, pattern[*pat_idx]) {
        path_it.next(); // Consume segment
        *pat_idx += 1;
    } else if let (Some(b_pat_idx), Some(b_path_it)) =
        (*backtrack_pat_idx, backtrack_path_it.as_mut())
    {
        // Backtrack: last ** matches one more segment
        if b_path_it.next().is_none() {
            return false;
        }
        *path_it = b_path_it.clone();
        *pat_idx = b_pat_idx + 1;
    } else {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::collections::BTreeMap;
    use std::fs;
    use tempfile::TempDir;

    // ==========================================================================
    // B4 — deterministic directory iteration order (nested-glob walk).
    // WalkDir must traverse in sorted file-name order so discovered match
    // order (and therefore link creation + printed output) is deterministic.
    // The fixture creates dirs in NON-alphabetical order (`b`, `a`, `c`), so
    // OS read_dir order differs from sorted order (`a`, `b`, `c`).
    // ==========================================================================

    fn make_config() -> Config {
        Config {
            source_dir: ".agents".to_string(),
            resolved_source_dir: None,
            compress_agents_md: false,
            default_agents: vec![],
            profiles: Default::default(),
            agents: BTreeMap::new(),
            agent_definitions: Default::default(),
            gitignore: Default::default(),
            mcp: Default::default(),
            mcp_servers: Default::default(),
            plugins: Default::default(),
        }
    }

    #[test]
    fn get_nested_glob_matches_returns_sorted_rel_paths() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        let search_root = root.join("deep");
        for name in ["b", "a", "c"] {
            let dir = search_root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("AGENTS.md"), "FIXED\n").unwrap();
        }

        let config_path = root.join("agentsync.toml");
        fs::write(&config_path, "").unwrap();
        let linker = Linker::new(make_config(), config_path);

        let matches = linker
            .get_nested_glob_matches(&search_root, "**/AGENTS.md", &[], &SyncOptions::default())
            .unwrap();

        let rels: Vec<String> = matches
            .iter()
            .map(|(_, rel)| rel.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            rels,
            vec![
                format!("a{}AGENTS.md", std::path::MAIN_SEPARATOR),
                format!("b{}AGENTS.md", std::path::MAIN_SEPARATOR),
                format!("c{}AGENTS.md", std::path::MAIN_SEPARATOR),
            ],
            "nested-glob discovery order must be sorted by file name"
        );
    }

    // ==========================================================================
    // expand_destination_template edge cases
    // ==========================================================================

    #[test]
    fn expand_destination_template_passes_through_unknown_placeholder() {
        let rel = Path::new("AGENTS.md");

        assert_eq!(
            Linker::expand_destination_template("{unknown}/{file_name}", rel),
            "{unknown}/AGENTS.md"
        );
    }

    #[test]
    fn expand_destination_template_handles_unterminated_brace_literally() {
        let rel = Path::new("AGENTS.md");

        assert_eq!(
            Linker::expand_destination_template("prefix-{file_name", rel),
            "prefix-{file_name"
        );
    }

    #[test]
    fn expand_destination_template_supports_multiple_placeholders_in_one_template() {
        let rel = Path::new("clients/agent-runtime/AGENTS.md");

        assert_eq!(
            Linker::expand_destination_template("{relative_path}/{stem}.{ext}.bak", rel),
            "clients/agent-runtime/AGENTS.md.bak"
        );
    }

    #[test]
    fn expand_destination_template_with_no_placeholders_is_unchanged() {
        let rel = Path::new("AGENTS.md");

        assert_eq!(
            Linker::expand_destination_template("static/CLAUDE.md", rel),
            "static/CLAUDE.md"
        );
    }

    // ==========================================================================
    // path_glob_match_iter edge cases
    // ==========================================================================

    #[test]
    fn path_glob_match_iter_handles_multiple_backtracks_for_leading_double_star() {
        // Requires the matcher to retry the leading "**" against successive
        // segments until the literal tail segment lines up.
        let pattern = ["**", "target.md"];

        assert!(path_glob_match_iter(
            "a/b/c/d/target.md".split('/'),
            &pattern
        ));
        assert!(!path_glob_match_iter(
            "a/b/c/d/target.txt".split('/'),
            &pattern
        ));
    }

    #[test]
    fn path_glob_match_iter_empty_path_matches_only_all_double_star_pattern() {
        assert!(path_glob_match_iter(std::iter::empty::<&str>(), &["**"]));
        assert!(!path_glob_match_iter(std::iter::empty::<&str>(), &["foo"]));
    }
}
