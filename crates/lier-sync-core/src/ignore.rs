// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use std::fs;
use std::path::Path;

pub const IGNORE_FILE_NAME: &str = ".liersyncignore";

#[derive(Debug, Clone)]
struct IgnoreRule {
    negated: bool,
    dir_only: bool,
    anchored: bool,
    pattern: String,
}

#[derive(Debug, Clone, Default)]
pub struct IgnoreRules {
    rules: Vec<IgnoreRule>,
}

impl IgnoreRules {
    pub fn empty() -> Self {
        Self { rules: Vec::new() }
    }

    pub fn load_for_dir(root_dir: &Path) -> Self {
        let path = root_dir.join(IGNORE_FILE_NAME);
        match fs::read_to_string(path) {
            Ok(content) => Self::parse(&content),
            Err(_) => Self::empty(),
        }
    }

    pub fn parse(content: &str) -> Self {
        let mut rules = Vec::new();
        for raw_line in content.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (negated, rest) = if let Some(stripped) = trimmed.strip_prefix('!') {
                (true, stripped.trim())
            } else {
                (false, trimmed)
            };
            if rest.is_empty() {
                continue;
            }
            let normalized = rest.replace('\\', "/");
            let dir_only = normalized.ends_with('/');
            let without_trailing = normalized.trim_end_matches('/');
            let anchored = without_trailing.starts_with('/');
            let pattern = without_trailing.trim_start_matches('/').to_string();
            if pattern.is_empty() {
                continue;
            }
            rules.push(IgnoreRule {
                negated,
                dir_only,
                anchored,
                pattern,
            });
        }
        Self { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn is_ignored(&self, rel_path: &str, is_dir: bool) -> bool {
        let norm = rel_path.replace('\\', "/");
        let norm = norm.trim_matches('/');
        if norm.is_empty() {
            return false;
        }
        let segments: Vec<&str> = norm.split('/').collect();
        let mut ignored = false;

        for rule in &self.rules {
            if rule_matches(rule, norm, &segments, is_dir) {
                ignored = !rule.negated;
            }
        }
        ignored
    }

    pub fn default_template() -> &'static str {
        "# LierSync ignore patterns (gitignore-style)\n\
         # Lines starting with # are comments; prefix ! to re-include.\n\
         \n\
         .git/\n\
         node_modules/\n\
         target/\n\
         *.tmp\n\
         *.part\n\
         Thumbs.db\n\
         .DS_Store\n"
    }
}

fn rule_matches(rule: &IgnoreRule, norm_path: &str, segments: &[&str], is_dir: bool) -> bool {
    if rule.dir_only {
        // Matches if any ancestor directory segment (or the path itself when is_dir) matches
        let check_count = if is_dir {
            segments.len()
        } else {
            segments.len().saturating_sub(1)
        };
        if rule.pattern.contains('/') {
            let prefix = format!("{}/", rule.pattern);
            return norm_path.starts_with(&prefix) || (is_dir && norm_path == rule.pattern);
        }
        return segments[..check_count]
            .iter()
            .any(|seg| glob_match(&rule.pattern, seg));
    }

    if rule.anchored || rule.pattern.contains('/') {
        if glob_match(&rule.pattern, norm_path) {
            return true;
        }
        let prefix = format!("{}/", rule.pattern);
        return norm_path.starts_with(&prefix);
    }

    segments.iter().any(|seg| glob_match(&rule.pattern, seg))
}

/// Simple `*` and `?` glob matcher (case-sensitive on Unix, case-insensitive on Windows).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || chars_equal(p[pi], t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

fn chars_equal(a: char, b: char) -> bool {
    #[cfg(windows)]
    {
        a.eq_ignore_ascii_case(&b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_rules_handle_dirs_globs_comments_and_negation() {
        let rules = IgnoreRules::parse(
            "# comment\n\
             \n\
             node_modules/\n\
             *.tmp\n\
             !important.tmp\n\
             build/output/*.log\n\
             Thumbs.db\n",
        );

        assert!(rules.is_ignored("node_modules/pkg/index.js", false));
        assert!(rules.is_ignored("sub/node_modules/a.txt", false));
        assert!(rules.is_ignored("node_modules", true));
        assert!(!rules.is_ignored("node_modules_backup/a.txt", false));

        assert!(rules.is_ignored("cache/file.tmp", false));
        assert!(!rules.is_ignored("important.tmp", false));

        assert!(rules.is_ignored("build/output/debug.log", false));
        assert!(!rules.is_ignored("build/other/debug.log", false));

        assert!(rules.is_ignored("photos/Thumbs.db", false));
        assert!(!rules.is_ignored("photos/vacation.jpg", false));
    }
}
