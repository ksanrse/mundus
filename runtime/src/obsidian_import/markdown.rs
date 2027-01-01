//! Obsidian Markdown -> Mundus `core.note` rich-text JSON (`doc`) event loop.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::{json, Value};

use super::frontmatter::Frontmatter;
use super::markdown_blocks::{
    append_frontmatter_properties, extract_plain_text, finish_container, push_block, push_inline,
    Container,
};
use super::wikilinks::{expand_inline_text, push_unique_ci, VaultLookup};

#[derive(Debug, Clone)]
pub struct ConvertedMarkdown {
    pub doc: Value,
    pub plain_text: String,
    pub tags: Vec<String>,
    pub related_note_ids: Vec<String>,
    pub unresolved_links: Vec<String>,
}

pub fn convert_markdown(body: &str, fm: &Frontmatter, lookup: &VaultLookup) -> ConvertedMarkdown {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_TABLES);

    let mut stack = vec![Container::Doc(Vec::new())];
    let mut marks: Vec<Value> = Vec::new();
    let mut tags = fm.tags.clone();
    let mut related = Vec::new();
    let mut unresolved = Vec::new();
    let mut pending_images: Vec<(String, String)> = Vec::new();
    let mut text_buf = String::new();

    for event in Parser::new_ext(body, options) {
        if let Event::Text(text) = event {
            if let Some(Container::CodeBlock { text: buf, .. }) = stack.last_mut() {
                buf.push_str(&text);
            } else if let Some(Container::Table { current_cell, .. }) = stack.last_mut() {
                current_cell.push_str(&text);
            } else if let Some(Container::Image { alt, .. }) = stack.last_mut() {
                alt.push_str(&text);
            } else {
                text_buf.push_str(&text);
            }
            continue;
        }
        flush_text_buf(
            &mut text_buf,
            &mut stack,
            &marks,
            lookup,
            &mut related,
            &mut unresolved,
            &mut tags,
            &mut pending_images,
        );
        match event {
            Event::Start(tag) => handle_start(tag, &mut stack, &mut marks),
            Event::End(end) => handle_end(end, &mut stack, &mut marks, &mut pending_images, lookup),
            Event::Code(code) => {
                if let Some(Container::Table { current_cell, .. }) = stack.last_mut() {
                    current_cell.push_str(&code);
                } else if let Some(Container::Image { alt, .. }) = stack.last_mut() {
                    alt.push_str(&code);
                } else if !code.is_empty() {
                    let mut code_marks = marks.clone();
                    code_marks.push(json!({ "type": "code" }));
                    push_inline(
                        &mut stack,
                        vec![json!({ "type": "text", "text": code.as_ref(), "marks": code_marks })],
                    );
                }
            }
            Event::SoftBreak => {
                if let Some(Container::Table { current_cell, .. }) = stack.last_mut() {
                    current_cell.push(' ');
                } else {
                    push_inline(&mut stack, vec![json!({ "type": "text", "text": " " })]);
                }
            }
            Event::HardBreak => push_inline(&mut stack, vec![json!({ "type": "hardBreak" })]),
            Event::Rule => push_block(&mut stack, json!({ "type": "horizontalRule" })),
            Event::TaskListMarker(checked) => {
                if let Some(Container::ListItem { task_checked, .. }) = stack.last_mut() {
                    *task_checked = Some(checked);
                }
            }
            _ => {}
        }
    }

    flush_text_buf(
        &mut text_buf,
        &mut stack,
        &marks,
        lookup,
        &mut related,
        &mut unresolved,
        &mut tags,
        &mut pending_images,
    );

    let mut content = match stack.pop() {
        Some(Container::Doc(blocks)) => blocks,
        _ => Vec::new(),
    };
    append_frontmatter_properties(&mut content, &fm.extra_props);
    if content.is_empty() {
        content.push(json!({ "type": "paragraph" }));
    }

    let mut clean_tags = Vec::new();
    for tag in tags {
        push_unique_ci(&mut clean_tags, &tag);
    }

    let doc = json!({ "type": "doc", "content": content });
    let plain_text = extract_plain_text(&doc);
    ConvertedMarkdown {
        doc,
        plain_text,
        tags: clean_tags,
        related_note_ids: related,
        unresolved_links: unresolved,
    }
}

fn handle_start(tag: Tag<'_>, stack: &mut Vec<Container>, marks: &mut Vec<Value>) {
    match tag {
        Tag::Paragraph => stack.push(Container::Paragraph(Vec::new())),
        Tag::Heading { level, .. } => stack.push(Container::Heading(level as u8, Vec::new())),
        Tag::BlockQuote(_) => stack.push(Container::Blockquote(Vec::new())),
        Tag::List(None) => stack.push(Container::BulletList(Vec::new())),
        Tag::List(Some(start)) => stack.push(Container::OrderedList(start.max(1), Vec::new())),
        Tag::Item => stack.push(Container::ListItem {
            blocks: Vec::new(),
            inline: Vec::new(),
            task_checked: None,
        }),
        Tag::CodeBlock(kind) => {
            let language = match kind {
                CodeBlockKind::Fenced(lang) => {
                    let first = lang.split_whitespace().next().unwrap_or("").trim();
                    (!first.is_empty()).then(|| first.to_owned())
                }
                CodeBlockKind::Indented => None,
            };
            stack.push(Container::CodeBlock {
                language,
                text: String::new(),
            });
        }
        Tag::Table(_) => stack.push(Container::Table {
            rows: Vec::new(),
            current_row: Vec::new(),
            current_cell: String::new(),
        }),
        Tag::TableHead | Tag::TableRow => {
            if let Some(Container::Table { current_row, .. }) = stack.last_mut() {
                current_row.clear();
            }
        }
        Tag::TableCell => {
            if let Some(Container::Table { current_cell, .. }) = stack.last_mut() {
                current_cell.clear();
            }
        }
        Tag::Strong => marks.push(json!({ "type": "bold" })),
        Tag::Emphasis => marks.push(json!({ "type": "italic" })),
        Tag::Strikethrough => marks.push(json!({ "type": "strike" })),
        Tag::Link { dest_url, .. } => {
            marks.push(json!({ "type": "link", "attrs": { "href": dest_url.as_ref() } }));
        }
        Tag::Image { dest_url, .. } => stack.push(Container::Image {
            dest: dest_url.to_string(),
            alt: String::new(),
        }),
        _ => {}
    }
}

fn handle_end(
    end: TagEnd,
    stack: &mut Vec<Container>,
    marks: &mut Vec<Value>,
    pending_images: &mut Vec<(String, String)>,
    lookup: &VaultLookup,
) {
    match end {
        TagEnd::Strong => pop_mark(marks, "bold"),
        TagEnd::Emphasis => pop_mark(marks, "italic"),
        TagEnd::Strikethrough => pop_mark(marks, "strike"),
        TagEnd::Link => pop_mark(marks, "link"),
        TagEnd::TableCell => {
            if let Some(Container::Table {
                current_row,
                current_cell,
                ..
            }) = stack.last_mut()
            {
                current_row.push(current_cell.trim().to_owned());
                current_cell.clear();
            }
        }
        TagEnd::TableHead | TagEnd::TableRow => {
            if let Some(Container::Table {
                rows, current_row, ..
            }) = stack.last_mut()
            {
                if !current_row.is_empty() {
                    rows.push(std::mem::take(current_row));
                }
            }
        }
        TagEnd::Paragraph
        | TagEnd::Heading(_)
        | TagEnd::BlockQuote(_)
        | TagEnd::List(_)
        | TagEnd::Item
        | TagEnd::CodeBlock
        | TagEnd::Table
        | TagEnd::Image => finish_container(stack, pending_images, lookup),
        _ => {}
    }
}

fn pop_mark(marks: &mut Vec<Value>, kind: &str) {
    if let Some(pos) = marks.iter().rposition(|m| m["type"] == kind) {
        marks.remove(pos);
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flushes coalesced markdown text into inline nodes and side-tables"
)]
fn flush_text_buf(
    text_buf: &mut String,
    stack: &mut [Container],
    marks: &[Value],
    lookup: &VaultLookup,
    related: &mut Vec<String>,
    unresolved: &mut Vec<String>,
    tags: &mut Vec<String>,
    pending_images: &mut Vec<(String, String)>,
) {
    if text_buf.is_empty() {
        return;
    }
    let text = std::mem::take(text_buf);
    let expanded = expand_inline_text(
        &text,
        marks,
        lookup,
        related,
        unresolved,
        tags,
        pending_images,
    );
    push_inline(stack, expanded);
}
