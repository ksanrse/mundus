//! Lightweight YAML frontmatter parser tailored for Obsidian Markdown files.
//!
//! Handles scalars, inline lists (`[a, b]`), block lists (`- item`), quoted
//! strings, tags, aliases, dates, and preserves remaining non-empty properties
//! so they can be rendered at the bottom of the imported note without loss.

#[derive(Debug, Clone, Default)]
pub struct Frontmatter {
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub created_raw: Option<String>,
    pub updated_raw: Option<String>,
    pub title: Option<String>,
    pub extra_props: Vec<(String, String)>,
}

/// Splits leading YAML frontmatter (`---\n...\n---`) from the Markdown body.
pub fn split_frontmatter(source: &str) -> (Frontmatter, &str) {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let Some(rest) = strip_fence_line(text) else {
        return (Frontmatter::default(), text);
    };
    let mut offset = 0usize;
    let mut closing = None;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            closing = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len();
    }
    let Some((yaml_end, body_start)) = closing else {
        return (Frontmatter::default(), text);
    };
    let yaml = &rest[..yaml_end];
    let body = &rest[body_start..];
    (parse_yaml_block(yaml), body)
}

fn strip_fence_line(text: &str) -> Option<&str> {
    let first_nl = text.find('\n')?;
    if text[..first_nl].trim() == "---" {
        Some(&text[first_nl + 1..])
    } else {
        None
    }
}

fn parse_yaml_block(yaml: &str) -> Frontmatter {
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    for raw_line in yaml.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(last) = entries.last_mut() {
                let val = unquote(item.trim());
                if !val.is_empty() {
                    last.1.push(val);
                }
            }
            continue;
        }
        let Some((key_raw, val_raw)) = raw_line.split_once(':') else {
            continue;
        };
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            continue;
        }
        let key = unquote(key_raw.trim());
        if key.is_empty() {
            continue;
        }
        let val_trimmed = val_raw.trim();
        let vals = parse_inline_values(val_trimmed);
        entries.push((key, vals));
    }

    let mut fm = Frontmatter::default();
    for (key, vals) in entries {
        let lower = key.to_lowercase();
        if vals.is_empty() {
            continue;
        }
        match lower.as_str() {
            "tags" | "tag" => {
                for v in vals {
                    for token in v.split([',', ' ']) {
                        let clean = token.trim().trim_start_matches('#');
                        if !clean.is_empty()
                            && !fm.tags.iter().any(|t| t.eq_ignore_ascii_case(clean))
                        {
                            fm.tags.push(clean.to_owned());
                        }
                    }
                }
            }
            "aliases" | "alias" => {
                for v in vals {
                    if !v.is_empty() {
                        fm.aliases.push(v);
                    }
                }
            }
            "title" => {
                if fm.title.is_none() {
                    fm.title = vals.into_iter().next();
                }
            }
            "date" | "created" | "created_at" | "creation_date" => {
                if fm.created_raw.is_none() || lower == "date" {
                    fm.created_raw = vals.first().cloned();
                }
                fm.extra_props.push((key, vals.join(", ")));
            }
            "updated" | "modified" | "modified_at" | "updated_at" => {
                if fm.updated_raw.is_none() {
                    fm.updated_raw = vals.first().cloned();
                }
                fm.extra_props.push((key, vals.join(", ")));
            }
            _ => {
                fm.extra_props.push((key, vals.join(", ")));
            }
        }
    }
    fm
}

fn parse_inline_values(raw: &str) -> Vec<String> {
    if raw.is_empty() || raw == "null" || raw == "~" || raw == "[]" {
        return Vec::new();
    }
    if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return inner
            .split(',')
            .map(|part| unquote(part.trim()))
            .filter(|s| !s.is_empty())
            .collect();
    }
    let cleaned = unquote(raw);
    if cleaned.is_empty() {
        Vec::new()
    } else {
        vec![cleaned]
    }
}

fn unquote(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}
