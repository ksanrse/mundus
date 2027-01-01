//! Obsidian wiki-links (`[[Target|Alias]]`), embeds (`![[file#frag|size]]`),
//! inline `#tags`, and vault target resolution.

use std::collections::HashMap;

use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct ParsedWikiRef {
    pub is_embed: bool,
    pub target: String,
    pub display: String,
}

#[derive(Debug, Clone, Default)]
pub struct VaultLookup {
    /// Lowercased relative path without `.md` -> note object id.
    by_rel_no_ext: HashMap<String, String>,
    /// Lowercased bare filename stem -> note object id.
    by_stem: HashMap<String, String>,
    /// Lowercased alias -> note object id.
    by_alias: HashMap<String, String>,
    /// Lowercased image rel path or bare filename -> `mundus://image/<sha256>`.
    images_by_rel: HashMap<String, String>,
    images_by_name: HashMap<String, String>,
}

impl VaultLookup {
    pub fn register_note(&mut self, rel_path: &str, stem: &str, aliases: &[String], id: &str) {
        let norm = normalize_target(rel_path);
        let no_ext = norm.strip_suffix(".md").unwrap_or(&norm).to_owned();
        self.by_rel_no_ext.insert(no_ext, id.to_owned());
        self.by_stem
            .entry(stem.trim().to_lowercase())
            .or_insert_with(|| id.to_owned());
        for alias in aliases {
            let key = alias.trim().to_lowercase();
            if !key.is_empty() {
                self.by_alias.entry(key).or_insert_with(|| id.to_owned());
            }
        }
    }

    pub fn register_image(&mut self, rel_path: &str, file_name: &str, address: &str) {
        let norm = normalize_target(rel_path);
        self.images_by_rel.insert(norm, address.to_owned());
        self.images_by_name
            .entry(file_name.trim().to_lowercase())
            .or_insert_with(|| address.to_owned());
    }

    pub fn resolve_note(&self, raw_target: &str) -> Option<&str> {
        let key = clean_link_target(raw_target);
        if key.is_empty() {
            return None;
        }
        let no_ext = key.strip_suffix(".md").unwrap_or(&key);
        self.by_rel_no_ext
            .get(no_ext)
            .or_else(|| {
                let leaf = no_ext.rsplit('/').next().unwrap_or(no_ext);
                self.by_stem.get(leaf)
            })
            .or_else(|| self.by_alias.get(no_ext))
            .map(String::as_str)
    }

    pub fn resolve_image(&self, raw_target: &str) -> Option<&str> {
        let key = clean_link_target(raw_target);
        if key.is_empty() {
            return None;
        }
        self.images_by_rel
            .get(&key)
            .or_else(|| {
                let leaf = key.rsplit('/').next().unwrap_or(&key);
                self.images_by_name.get(leaf)
            })
            .map(String::as_str)
    }
}

pub fn clean_link_target(raw: &str) -> String {
    let without_pipe = raw.split('|').next().unwrap_or(raw);
    let without_frag = without_pipe.split('#').next().unwrap_or(without_pipe);
    normalize_target(without_frag)
}

pub fn normalize_target(raw: &str) -> String {
    let decoded = percent_decode(raw.trim());
    decoded
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_lowercase()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

pub fn expand_inline_text(
    text: &str,
    marks: &[Value],
    lookup: &VaultLookup,
    related_ids: &mut Vec<String>,
    unresolved: &mut Vec<String>,
    inline_tags: &mut Vec<String>,
    embedded_images: &mut Vec<(String, String)>,
) -> Vec<Value> {
    extract_inline_tags(text, inline_tags);
    let mut nodes = Vec::new();
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let Some(rel_open) = text[cursor..].find("[[") else {
            push_text_node(&mut nodes, &text[cursor..], marks);
            break;
        };
        let open = cursor + rel_open;
        let is_embed = open > cursor && bytes[open - 1] == b'!';
        let prefix_end = if is_embed { open - 1 } else { open };
        if prefix_end > cursor {
            push_text_node(&mut nodes, &text[cursor..prefix_end], marks);
        }
        let after_open = open + 2;
        let Some(rel_close) = text[after_open..].find("]]") else {
            push_text_node(&mut nodes, &text[prefix_end..], marks);
            break;
        };
        let parsed = parse_wiki_inner(&text[after_open..after_open + rel_close], is_embed);
        cursor = after_open + rel_close + 2;

        if parsed.is_embed {
            if let Some(img_src) = lookup.resolve_image(&parsed.target) {
                embedded_images.push((img_src.to_owned(), parsed.display));
            } else if let Some(note_id) = lookup.resolve_note(&parsed.target) {
                push_unique(related_ids, note_id);
                push_link_node(
                    &mut nodes,
                    &parsed.display,
                    &format!("mundus://note/{note_id}"),
                    marks,
                );
            } else if !parsed.display.is_empty() {
                push_text_node(&mut nodes, &parsed.display, marks);
            }
        } else if let Some(note_id) = lookup.resolve_note(&parsed.target) {
            push_unique(related_ids, note_id);
            push_link_node(
                &mut nodes,
                &parsed.display,
                &format!("mundus://note/{note_id}"),
                marks,
            );
        } else {
            if !parsed.target.trim().is_empty() {
                push_unique(unresolved, parsed.target.trim());
            }
            push_text_node(&mut nodes, &parsed.display, marks);
        }
    }
    nodes
}

/// Quick scan of raw Markdown body (outside fenced code blocks) to count/list
/// wiki-links, embeds, and inline tags during `scan`.
pub fn quick_scan_refs(body: &str) -> (Vec<ParsedWikiRef>, Vec<String>) {
    let mut refs = Vec::new();
    let mut tags = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let cleaned = strip_inline_code(line);
        extract_inline_tags(&cleaned, &mut tags);
        let mut rest = cleaned.as_str();
        while let Some(pos) = rest.find("[[") {
            let is_embed = pos > 0 && rest.as_bytes()[pos - 1] == b'!';
            let after = &rest[pos + 2..];
            let Some(end) = after.find("]]") else {
                break;
            };
            refs.push(parse_wiki_inner(&after[..end], is_embed));
            rest = &after[end + 2..];
        }
    }
    (refs, tags)
}

fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
        } else if !in_code {
            out.push(ch);
        }
    }
    out
}

fn parse_wiki_inner(inner: &str, is_embed: bool) -> ParsedWikiRef {
    let (target_part, alias_part) = match inner.split_once('|') {
        Some((t, a)) => (t.trim(), Some(a.trim())),
        None => (inner.trim(), None),
    };
    let bare_target = target_part.split('#').next().unwrap_or(target_part).trim();
    let fallback_label = bare_target.rsplit('/').next().unwrap_or(bare_target).trim();
    let display = match alias_part {
        Some(alias)
            if !alias.is_empty()
                && !(is_embed && alias.chars().all(|c| c.is_ascii_digit() || c == 'x')) =>
        {
            alias.to_owned()
        }
        _ => fallback_label.to_owned(),
    };
    ParsedWikiRef {
        is_embed,
        target: target_part.to_owned(),
        display,
    }
}

pub fn extract_inline_tags(text: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '#' {
            let prev_ok = i == 0
                || chars[i - 1].is_whitespace()
                || matches!(chars[i - 1], '(' | '[' | ',' | ';');
            if prev_ok && i + 1 < chars.len() && is_tag_start(chars[i + 1]) {
                let mut end = i + 1;
                while end < chars.len() && is_tag_char(chars[end]) {
                    end += 1;
                }
                let tag: String = chars[i + 1..end].iter().collect();
                let tag = tag.trim_end_matches('/');
                if !tag.is_empty() && !tag.chars().all(|c| c.is_ascii_digit()) {
                    push_unique_ci(out, tag);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

fn is_tag_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

fn push_text_node(nodes: &mut Vec<Value>, text: &str, marks: &[Value]) {
    if text.is_empty() {
        return;
    }
    if marks.is_empty() {
        nodes.push(json!({ "type": "text", "text": text }));
    } else {
        nodes.push(json!({ "type": "text", "text": text, "marks": marks }));
    }
}

fn push_link_node(nodes: &mut Vec<Value>, label: &str, href: &str, base_marks: &[Value]) {
    if label.is_empty() {
        return;
    }
    let mut marks = base_marks.to_vec();
    marks.push(json!({ "type": "link", "attrs": { "href": href } }));
    nodes.push(json!({ "type": "text", "text": label, "marks": marks }));
}

pub fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|existing| existing == item) {
        list.push(item.to_owned());
    }
}

pub fn push_unique_ci(list: &mut Vec<String>, item: &str) {
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(item))
    {
        list.push(item.to_owned());
    }
}
