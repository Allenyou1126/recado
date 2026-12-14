use crate::{RenderError, mdast::Md};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use url::Url;

#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Hast {
    Root {
        children: Vec<Hast>,
    },
    Text {
        value: String,
    },
    Element {
        tag_name: &'static str,
        properties: Map<String, Value>,
        children: Vec<Hast>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
}
fn text(value: impl Into<String>) -> Hast {
    Hast::Text {
        value: value.into(),
    }
}
fn el(tag_name: &'static str, children: Vec<Hast>) -> Hast {
    Hast::Element {
        tag_name,
        properties: Map::new(),
        children,
        data: None,
    }
}
fn lines(nodes: Vec<Hast>, wrap: bool) -> Vec<Hast> {
    let mut result = Vec::new();
    for n in nodes {
        if wrap || !result.is_empty() {
            result.push(text("\n"))
        }
        result.push(n)
    }
    if wrap && !result.is_empty() {
        result.push(text("\n"))
    }
    result
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
impl Hast {
    fn prop(mut self, key: &str, value: Value) -> Self {
        if let Self::Element { properties, .. } = &mut self
            && !value.is_null()
        {
            properties.insert(key.into(), value);
        }
        self
    }
    pub fn html(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }
    fn write(&self, s: &mut String) {
        match self {
            Self::Root { children } => {
                for c in children {
                    c.write(s)
                }
            }
            Self::Text { value } => s.push_str(&escape(value)),
            Self::Element {
                tag_name,
                properties,
                children,
                ..
            } => {
                s.push('<');
                s.push_str(tag_name);
                for (key, val) in properties {
                    if *val == false {
                        continue;
                    }
                    s.push(' ');
                    s.push_str(if key == "className" { "class" } else { key });
                    if *val == true {
                        continue;
                    }
                    let a = match val {
                        Value::String(x) => x.clone(),
                        Value::Array(a) => a
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" "),
                        _ => val.to_string(),
                    };
                    s.push_str("=\"");
                    s.push_str(&escape(&a));
                    s.push('"');
                }
                s.push('>');
                if matches!(*tag_name, "br" | "hr" | "img" | "input") {
                    return;
                }
                for c in children {
                    c.write(s)
                }
                s.push_str("</");
                s.push_str(tag_name);
                s.push('>');
            }
        }
    }
}

// No raw elements or property maps from the sender enter this tree. URL checks
// apply equally to inline links and resolved reference definitions.
fn address(raw: &str, image: bool) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    match (image, url.scheme()) {
        (_, "https") | (false, "http" | "mailto") => Some(url.into()),
        _ => None,
    }
}
fn link(url: &str, title: &Option<String>, children: Vec<Hast>) -> Hast {
    let Some(href) = address(url, false) else {
        return el("span", children);
    };
    el("a", children)
        .prop("href", json!(href))
        .prop("title", json!(title))
        .prop("rel", json!(["nofollow", "ugc", "noopener", "noreferrer"]))
}
fn image(url: &str, title: &Option<String>, alt: &str) -> Hast {
    let Some(src) = address(url, true) else {
        return text(alt);
    };
    el("img", vec![])
        .prop("src", json!(src))
        .prop("title", json!(title))
        .prop("alt", json!(alt))
}

#[derive(Default)]
struct Context<'a> {
    definitions: HashMap<&'a str, (&'a str, &'a Option<String>)>,
}
impl<'a> Context<'a> {
    fn collect(&mut self, n: &'a Md) {
        match n {
            Md::Definition {
                url,
                title,
                identifier,
                ..
            } => {
                self.definitions.entry(identifier).or_insert((url, title));
            }
            Md::Root { children }
            | Md::Blockquote { children }
            | Md::List { children, .. }
            | Md::ListItem { children, .. } => {
                for c in children {
                    self.collect(c)
                }
            }
            _ => (),
        }
    }
    fn all(&self, nodes: &[Md]) -> Vec<Hast> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                Md::Definition { .. } => (),
                Md::Break => {
                    out.push(el("br", vec![]));
                    out.push(text("\n"))
                }
                _ => out.push(self.node(n)),
            }
        }
        out
    }
    fn node(&self, n: &Md) -> Hast {
        use Md::*;
        match n {
            Root { children } => Hast::Root {
                children: lines(self.all(children), false),
            },
            Heading { children, depth } => el(
                ["h1", "h2", "h3", "h4", "h5", "h6"][*depth as usize - 1],
                self.all(children),
            ),
            Paragraph { children } => el("p", self.all(children)),
            Blockquote { children } => el("blockquote", lines(self.all(children), true)),
            Text { value } | Html { value } => text(value),
            ThematicBreak => el("hr", vec![]),
            Strong { children } => el("strong", self.all(children)),
            Emphasis { children } => el("em", self.all(children)),
            Delete { children } => el("del", self.all(children)),
            InlineCode { value } => el("code", vec![text(value.replace(['\n', '\r'], " "))]),
            Code { lang, meta, value } => {
                let mut code = el(
                    "code",
                    vec![text(if value.is_empty() {
                        String::new()
                    } else {
                        format!("{value}\n")
                    })],
                );
                if let Some(lang) = lang
                    && lang
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "._+#-".contains(c))
                {
                    code = code.prop("className", json!([format!("language-{lang}")]))
                }
                if let Some(meta) = meta
                    && let Hast::Element { data, .. } = &mut code
                {
                    *data = Some(json!({"meta":meta}));
                }
                el("pre", vec![code])
            }
            InlineMath { value, .. } => el("code", vec![text(value)])
                .prop("className", json!(["language-math", "math-inline"])),
            Math { value, .. } => el(
                "pre",
                vec![
                    el("code", vec![text(value)])
                        .prop("className", json!(["language-math", "math-display"])),
                ],
            ),
            Link {
                url,
                title,
                children,
            } => link(url, title, self.all(children)),
            Image { url, title, alt } => image(url, title, alt),
            LinkReference {
                identifier,
                children,
                ..
            } => match self.definitions.get(identifier.as_str()) {
                Some((url, title)) => link(url, title, self.all(children)),
                None => el("span", self.all(children)),
            },
            ImageReference {
                identifier, alt, ..
            } => match self.definitions.get(identifier.as_str()) {
                Some((url, title)) => image(url, title, alt),
                None => text(alt),
            },
            List {
                ordered,
                start,
                spread,
                children,
            } => {
                let loose = *spread
                    || children
                        .iter()
                        .any(|c| matches!(c, ListItem { spread: true, .. }));
                let items = children.iter().map(|n| self.item(n, loose)).collect();
                let mut list = el(if *ordered { "ol" } else { "ul" }, lines(items, true));
                if let Some(start) = start
                    && *start != 1
                {
                    list = list.prop("start", json!(start))
                }
                if children.iter().any(|n| {
                    matches!(
                        n,
                        ListItem {
                            checked: Some(_),
                            ..
                        }
                    )
                }) {
                    list = list.prop("className", json!(["contains-task-list"]))
                }
                list
            }
            Table { align, children } => self.table(align, children),
            Break | Definition { .. } | ListItem { .. } | TableRow { .. } | TableCell { .. } => {
                unreachable!("handled by container")
            }
        }
    }
    fn item(&self, n: &Md, loose: bool) -> Hast {
        let Md::ListItem {
            checked, children, ..
        } = n
        else {
            unreachable!()
        };
        let mut blocks = self.all(children);
        if let Some(checked) = checked {
            if !matches!(blocks.first(), Some(Hast::Element { tag_name: "p", .. })) {
                blocks.insert(0, el("p", vec![]))
            }
            if let Hast::Element { children, .. } = &mut blocks[0] {
                if !children.is_empty() {
                    children.insert(0, text(" "))
                }
                children.insert(
                    0,
                    el("input", vec![])
                        .prop("type", json!("checkbox"))
                        .prop("disabled", json!(true))
                        .prop("checked", json!(checked)),
                );
            }
        }
        let mut items = vec![];
        let mut end = false;
        for (i, b) in blocks.into_iter().enumerate() {
            end = loose || !matches!(b, Hast::Element { tag_name: "p", .. });
            if end || i != 0 {
                items.push(text("\n"))
            }
            if !loose
                && let Hast::Element {
                    tag_name: "p",
                    children,
                    ..
                } = b
            {
                items.extend(children)
            } else {
                items.push(b)
            }
        }
        if end {
            items.push(text("\n"))
        }
        let li = el("li", items);
        if checked.is_some() {
            li.prop("className", json!(["task-list-item"]))
        } else {
            li
        }
    }
    fn table(&self, align: &[Option<&str>], rows: &[Md]) -> Hast {
        let mut groups = Vec::new();
        let mut body = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let Md::TableRow { children } = row else {
                unreachable!()
            };
            let cells = align
                .iter()
                .enumerate()
                .map(|(j, a)| {
                    let content = match children.get(j) {
                        Some(Md::TableCell { children }) => self.all(children),
                        _ => vec![],
                    };
                    el(if i == 0 { "th" } else { "td" }, content).prop("align", json!(a))
                })
                .collect();
            let row = el("tr", lines(cells, true));
            if i == 0 {
                groups.push(el("thead", lines(vec![row], true)))
            } else {
                body.push(row)
            }
        }
        if !body.is_empty() {
            groups.push(el("tbody", lines(body, true)))
        }
        el("table", lines(groups, true))
    }
}

pub fn transform(tree: &Md) -> Result<Hast, RenderError> {
    let mut ctx = Context::default();
    ctx.collect(tree);
    // Budget materialized references, including URL normalization and attribute
    // escaping, before cloning a definition into any of its uses. Cache the
    // estimate by definition so repeated references don't reparse long URLs.
    let mut costs = HashMap::new();
    let mut remaining = crate::OUTPUT_LIMIT;
    let mut pending = vec![tree];
    let mut cells = 0;
    while let Some(n) = pending.pop() {
        let extra = match n {
            Md::LinkReference { identifier, .. } | Md::ImageReference { identifier, .. } => {
                *costs.entry(identifier.as_str()).or_insert_with(|| {
                    let Some((url, title)) = ctx.definitions.get(identifier.as_str()) else {
                        return 0;
                    };
                    address(url, false).map_or(0, |href| {
                        escape(&href).len() + title.as_deref().map_or(0, |s| escape(s).len())
                    })
                })
            }
            Md::Html { value }
            | Md::Text { value }
            | Md::InlineCode { value }
            | Md::Code { value, .. }
            | Md::Math { value, .. }
            | Md::InlineMath { value, .. } => value.len(),
            _ => 0,
        };
        remaining = remaining
            .checked_sub(32 + extra)
            .ok_or(RenderError::Limit)?;
        match n {
            Md::Table { align, children } => {
                cells += align.len() * children.len();
                if cells > 5000 {
                    return Err(RenderError::Limit);
                }
                pending.extend(children);
            }
            Md::Root { children }
            | Md::Blockquote { children }
            | Md::Heading { children, .. }
            | Md::Paragraph { children }
            | Md::Strong { children }
            | Md::Emphasis { children }
            | Md::Delete { children }
            | Md::TableRow { children }
            | Md::TableCell { children }
            | Md::Link { children, .. }
            | Md::LinkReference { children, .. }
            | Md::List { children, .. }
            | Md::ListItem { children, .. } => pending.extend(children),
            _ => (),
        }
    }
    Ok(ctx.node(tree))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_expansion_is_bounded_before_building_hast() {
        let definition = format!(
            "[x]: https://example.org/{} \"{}\"",
            "a".repeat(1600),
            "b".repeat(900)
        );
        for item in ["[x] ", "![x] "] {
            let body = format!("{}\n\n{definition}", item.repeat(300));
            let parsed = crate::mdast::parse(&body).unwrap();
            assert!(matches!(transform(&parsed), Err(RenderError::Limit)));
        }
    }
}
