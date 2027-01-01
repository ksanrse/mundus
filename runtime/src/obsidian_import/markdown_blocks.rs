//! Rich-text block container assembly, callouts, tables, and plain-text extraction.

use serde_json::{json, Value};

use super::wikilinks::VaultLookup;

pub enum Container {
    Doc(Vec<Value>),
    Paragraph(Vec<Value>),
    Heading(u8, Vec<Value>),
    Blockquote(Vec<Value>),
    BulletList(Vec<Value>),
    OrderedList(u64, Vec<Value>),
    ListItem {
        blocks: Vec<Value>,
        inline: Vec<Value>,
        task_checked: Option<bool>,
    },
    CodeBlock {
        language: Option<String>,
        text: String,
    },
    Table {
        rows: Vec<Vec<String>>,
        current_row: Vec<String>,
        current_cell: String,
    },
    Image {
        dest: String,
        alt: String,
    },
}

pub fn finish_container(
    stack: &mut Vec<Container>,
    pending_images: &mut Vec<(String, String)>,
    lookup: &VaultLookup,
) {
    let Some(container) = stack.pop() else {
        return;
    };
    match container {
        Container::Paragraph(inline) => {
            if !inline.is_empty() {
                push_block(stack, json!({ "type": "paragraph", "content": inline }));
            }
            for (src, alt) in pending_images.drain(..) {
                push_block(
                    stack,
                    json!({ "type": "image", "attrs": { "src": src, "alt": alt, "title": null } }),
                );
            }
        }
        Container::Heading(level, inline) => {
            push_block(
                stack,
                json!({
                    "type": "heading",
                    "attrs": { "level": level.clamp(1, 6) },
                    "content": inline
                }),
            );
        }
        Container::Blockquote(mut blocks) => {
            rewrite_callout_header(&mut blocks);
            if blocks.is_empty() {
                blocks.push(json!({ "type": "paragraph" }));
            }
            push_block(stack, json!({ "type": "blockquote", "content": blocks }));
        }
        Container::BulletList(items) => {
            if items.is_empty() {
                return;
            }
            let is_task_list = items.iter().all(|item| item["type"] == "taskItem");
            let node_type = if is_task_list {
                "taskList"
            } else {
                "bulletList"
            };
            let normalized = if is_task_list {
                items
            } else {
                normalize_list_items(items)
            };
            push_block(stack, json!({ "type": node_type, "content": normalized }));
        }
        Container::OrderedList(start, items) => {
            if !items.is_empty() {
                push_block(
                    stack,
                    json!({
                        "type": "orderedList",
                        "attrs": { "start": start.max(1) },
                        "content": normalize_list_items(items)
                    }),
                );
            }
        }
        Container::ListItem {
            mut blocks,
            inline,
            task_checked,
        } => {
            if !inline.is_empty() {
                blocks.insert(0, json!({ "type": "paragraph", "content": inline }));
            }
            if blocks.is_empty() {
                blocks.push(json!({ "type": "paragraph" }));
            }
            let node = match task_checked {
                Some(checked) => json!({
                    "type": "taskItem",
                    "attrs": { "checked": checked },
                    "content": blocks
                }),
                None => json!({ "type": "listItem", "content": blocks }),
            };
            push_block(stack, node);
        }
        Container::CodeBlock { language, text } => {
            let trimmed = text.trim_end_matches('\n');
            let content = if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![json!({ "type": "text", "text": trimmed })]
            };
            push_block(
                stack,
                json!({
                    "type": "codeBlock",
                    "attrs": { "language": language },
                    "content": content
                }),
            );
        }
        Container::Table { rows, .. } => {
            if !rows.is_empty() {
                push_block(stack, format_table_block(&rows));
            }
        }
        Container::Image { dest, alt } => {
            if let Some(src) = lookup.resolve_image(&dest) {
                pending_images.push((src.to_owned(), alt));
            } else if dest.starts_with("http://") || dest.starts_with("https://") {
                pending_images.push((dest, alt));
            } else if !alt.is_empty() {
                push_inline(stack, vec![json!({ "type": "text", "text": alt })]);
            }
        }
        Container::Doc(blocks) => stack.push(Container::Doc(blocks)),
    }
}

pub fn push_inline(stack: &mut [Container], mut nodes: Vec<Value>) {
    if nodes.is_empty() {
        return;
    }
    match stack.last_mut() {
        Some(Container::Paragraph(buf)) | Some(Container::Heading(_, buf)) => {
            buf.append(&mut nodes);
        }
        Some(Container::ListItem { inline, .. }) => inline.append(&mut nodes),
        Some(Container::Doc(blocks)) | Some(Container::Blockquote(blocks)) => {
            blocks.push(json!({ "type": "paragraph", "content": nodes }));
        }
        _ => {}
    }
}

pub fn push_block(stack: &mut [Container], node: Value) {
    match stack.last_mut() {
        Some(Container::Doc(blocks))
        | Some(Container::Blockquote(blocks))
        | Some(Container::BulletList(blocks))
        | Some(Container::OrderedList(_, blocks))
        | Some(Container::ListItem { blocks, .. }) => blocks.push(node),
        _ => {}
    }
}

pub fn append_frontmatter_properties(content: &mut Vec<Value>, props: &[(String, String)]) {
    if props.is_empty() {
        return;
    }
    content.push(json!({ "type": "horizontalRule" }));
    content.push(json!({
        "type": "heading",
        "attrs": { "level": 3 },
        "content": [{ "type": "text", "text": "Свойства" }]
    }));
    let mut rows = vec![vec!["Свойство".to_owned(), "Значение".to_owned()]];
    for (k, v) in props {
        rows.push(vec![k.clone(), v.clone()]);
    }
    content.push(format_table_block(&rows));
}

pub fn extract_plain_text(doc: &Value) -> String {
    let mut out = String::new();
    collect_text(doc, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_list_items(items: Vec<Value>) -> Vec<Value> {
    items
        .into_iter()
        .map(|item| {
            if item["type"] == "taskItem" {
                json!({ "type": "listItem", "content": item["content"] })
            } else {
                item
            }
        })
        .collect()
}

fn rewrite_callout_header(blocks: &mut [Value]) {
    let Some(content) = blocks
        .first_mut()
        .and_then(|n| n.get_mut("content"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let Some(first_text) = content
        .first()
        .and_then(|n| n.get("text"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let trimmed = first_text.trim_start();
    if !trimmed.starts_with("[!") {
        return;
    }
    let Some(close) = trimmed.find(']') else {
        return;
    };
    let kind = trimmed[2..close].split('|').next().unwrap_or("").trim();
    let rest = trimmed[close + 1..].trim_start_matches(['+', '-']).trim();
    let label = if !rest.is_empty() {
        rest.to_owned()
    } else if !kind.is_empty() {
        kind.to_owned()
    } else {
        return;
    };
    content[0] = json!({
        "type": "text",
        "text": label,
        "marks": [{ "type": "bold" }]
    });
}

fn format_table_block(rows: &[Vec<String>]) -> Value {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![3usize; cols];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let mut lines = Vec::new();
    for (r_idx, row) in rows.iter().enumerate() {
        let formatted: Vec<String> = (0..cols)
            .map(|c| {
                let text = row.get(c).map(String::as_str).unwrap_or("");
                let pad = widths[c].saturating_sub(text.chars().count());
                format!("{text}{}", " ".repeat(pad))
            })
            .collect();
        lines.push(format!("| {} |", formatted.join(" | ")));
        if r_idx == 0 && rows.len() > 1 {
            let sep: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
            lines.push(format!("| {} |", sep.join(" | ")));
        }
    }
    json!({
        "type": "codeBlock",
        "attrs": { "language": null },
        "content": [{ "type": "text", "text": lines.join("\n") }]
    })
}

fn collect_text(node: &Value, out: &mut String) {
    if let Some(text) = node.get("text").and_then(Value::as_str) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(text);
    }
    if let Some(children) = node.get("content").and_then(Value::as_array) {
        for child in children {
            collect_text(child, out);
        }
    }
}
