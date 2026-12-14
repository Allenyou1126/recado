use crate::RenderError;
use markdown::{
    Constructs, ParseOptions,
    mdast::{AlignKind, Node, ReferenceKind},
};
use serde::Serialize;
use serde_json::{Value, json};

/// Our public dialect. Deliberately has no unist position or MDX fields.
#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Md {
    Root {
        children: Vec<Md>,
    },
    Paragraph {
        children: Vec<Md>,
    },
    Heading {
        depth: u8,
        children: Vec<Md>,
    },
    Blockquote {
        children: Vec<Md>,
    },
    List {
        ordered: bool,
        start: Option<u32>,
        spread: bool,
        children: Vec<Md>,
    },
    ListItem {
        spread: bool,
        checked: Option<bool>,
        children: Vec<Md>,
    },
    ThematicBreak,
    Break,
    Text {
        value: String,
    },
    Html {
        value: String,
    },
    Strong {
        children: Vec<Md>,
    },
    Emphasis {
        children: Vec<Md>,
    },
    Delete {
        children: Vec<Md>,
    },
    InlineCode {
        value: String,
    },
    Code {
        value: String,
        lang: Option<String>,
        meta: Option<String>,
    },
    InlineMath {
        value: String,
        data: Value,
    },
    Math {
        value: String,
        meta: Option<String>,
        data: Value,
    },
    Table {
        align: Vec<Option<&'static str>>,
        children: Vec<Md>,
    },
    TableRow {
        children: Vec<Md>,
    },
    TableCell {
        children: Vec<Md>,
    },
    Link {
        url: String,
        title: Option<String>,
        children: Vec<Md>,
    },
    Image {
        url: String,
        title: Option<String>,
        alt: String,
    },
    Definition {
        url: String,
        title: Option<String>,
        identifier: String,
        label: Option<String>,
    },
    LinkReference {
        identifier: String,
        label: Option<String>,
        reference_type: &'static str,
        children: Vec<Md>,
    },
    ImageReference {
        identifier: String,
        label: Option<String>,
        reference_type: &'static str,
        alt: String,
    },
}
fn kind(r: ReferenceKind) -> &'static str {
    match r {
        ReferenceKind::Shortcut => "shortcut",
        ReferenceKind::Collapsed => "collapsed",
        ReferenceKind::Full => "full",
    }
}
pub fn parse(source: &str) -> Result<Md, RenderError> {
    let opts = ParseOptions {
        constructs: Constructs {
            gfm_footnote_definition: false,
            gfm_label_start_footnote: false,
            math_flow: true,
            math_text: true,
            ..Constructs::gfm()
        },
        ..Default::default()
    };
    let raw = markdown::to_mdast(source, &opts).map_err(|_| RenderError::Invalid)?;
    // Check depth before converting or recursively dropping the parser tree.
    let mut pending = vec![(&raw, 0)];
    let mut count = 0;
    while let Some((n, depth)) = pending.pop() {
        count += 1;
        if depth > 32 || count > 5000 {
            let mut stack = vec![raw];
            while let Some(mut n) = stack.pop() {
                if let Some(c) = n.children_mut() {
                    stack.append(c);
                }
            }
            return Err(RenderError::Limit);
        }
        if let Some(children) = n.children() {
            pending.extend(children.iter().map(|c| (c, depth + 1)))
        }
    }
    convert(raw)
}
fn children(items: Vec<Node>) -> Result<Vec<Md>, RenderError> {
    items.into_iter().map(convert).collect()
}
fn convert(node: Node) -> Result<Md, RenderError> {
    use Md::*;
    Ok(match node {
        Node::Root(n) => Root {
            children: children(n.children)?,
        },
        Node::Paragraph(n) => Paragraph {
            children: children(n.children)?,
        },
        Node::Heading(n) => Heading {
            depth: n.depth,
            children: children(n.children)?,
        },
        Node::Blockquote(n) => Blockquote {
            children: children(n.children)?,
        },
        Node::List(n) => List {
            ordered: n.ordered,
            start: n.start,
            spread: n.spread,
            children: children(n.children)?,
        },
        Node::ListItem(n) => ListItem {
            spread: n.spread,
            checked: n.checked,
            children: children(n.children)?,
        },
        Node::ThematicBreak(_) => ThematicBreak,
        Node::Break(_) => Break,
        Node::Text(n) => Text { value: n.value },
        Node::Html(n) => Html { value: n.value },
        Node::Strong(n) => Strong {
            children: children(n.children)?,
        },
        Node::Emphasis(n) => Emphasis {
            children: children(n.children)?,
        },
        Node::Delete(n) => Delete {
            children: children(n.children)?,
        },
        Node::InlineCode(n) => InlineCode { value: n.value },
        Node::Code(n) => Code {
            value: n.value,
            lang: n.lang,
            meta: n.meta,
        },
        Node::InlineMath(n) => InlineMath {
            data: json!({"hName":"code","hProperties":{"className":["language-math","math-inline"]},"hChildren":[{"type":"text","value":n.value}]}),
            value: n.value,
        },
        Node::Math(n) => Math {
            data: json!({"hName":"pre","hChildren":[{"type":"element","tagName":"code","properties":{"className":["language-math","math-display"]},"children":[{"type":"text","value":n.value}]}]}),
            value: n.value,
            meta: n.meta,
        },
        Node::Table(n) => Table {
            align: n
                .align
                .into_iter()
                .map(|a| match a {
                    AlignKind::Left => Some("left"),
                    AlignKind::Center => Some("center"),
                    AlignKind::Right => Some("right"),
                    AlignKind::None => None,
                })
                .collect(),
            children: children(n.children)?,
        },
        Node::TableRow(n) => TableRow {
            children: children(n.children)?,
        },
        Node::TableCell(n) => TableCell {
            children: children(n.children)?,
        },
        Node::Link(n) => Link {
            url: n.url,
            title: n.title,
            children: children(n.children)?,
        },
        Node::Image(n) => Image {
            url: n.url,
            title: n.title,
            alt: n.alt,
        },
        Node::Definition(n) => Definition {
            url: n.url,
            title: n.title,
            identifier: n.identifier,
            label: n.label,
        },
        Node::LinkReference(n) => LinkReference {
            identifier: n.identifier,
            label: n.label,
            reference_type: kind(n.reference_kind),
            children: children(n.children)?,
        },
        Node::ImageReference(n) => ImageReference {
            identifier: n.identifier,
            label: n.label,
            reference_type: kind(n.reference_kind),
            alt: n.alt,
        },
        _ => return Err(RenderError::Invalid),
    })
}
