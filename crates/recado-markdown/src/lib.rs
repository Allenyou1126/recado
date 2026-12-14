//! Comment body transformations, independent of storage and HTTP.
mod hast;
mod mdast;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::VecDeque, sync::Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Mdast,
    Hast,
    #[default]
    Html,
}

#[derive(thiserror::Error, Debug)]
pub enum RenderError {
    #[error("comment exceeds rendering limits")]
    Limit,
    #[error("unsupported Markdown construct")]
    Invalid,
    #[error("could not serialize comment")]
    Json(#[from] serde_json::Error),
}

// The only variable inputs are the source and format. Policy and engine version
// are fixed for a renderer's lifetime; a restart creates a fresh cache.
struct Entry {
    source: String,
    format: Format,
    payload: Vec<u8>,
}
impl Entry {
    fn weight(&self) -> usize {
        self.source.capacity() + self.payload.capacity() + size_of::<Self>()
    }
}
#[derive(Default)]
struct Cache {
    entries: VecDeque<Entry>,
    used: usize,
}
pub struct Renderer {
    capacity: usize,
    cache: Mutex<Cache>,
}
impl Renderer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            cache: Mutex::default(),
        }
    }
    pub fn cached_bytes(&self) -> usize {
        self.cache.lock().unwrap().used
    }
    pub fn render(&self, source: &str, format: Format) -> Result<Value, RenderError> {
        if source.chars().count() > 10_000 {
            return Err(RenderError::Limit);
        }
        if format == Format::Markdown {
            return Ok(Value::String(source.into()));
        }
        let hit = self
            .cache
            .lock()
            .unwrap()
            .entries
            .iter()
            .rev()
            .find(|e| e.source == source && e.format == format)
            .map(|e| e.payload.clone());
        if let Some(bytes) = hit {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        let tree = mdast::parse(source)?;
        let result = match format {
            Format::Markdown => unreachable!(),
            Format::Mdast => serde_json::to_value(tree)?,
            Format::Hast => serde_json::to_value(hast::transform(&tree)?)?,
            Format::Html => Value::String(hast::transform(&tree)?.html()),
        };
        let payload = serde_json::to_vec(&result)?;
        if payload.len() > 512 * 1024 {
            return Err(RenderError::Limit);
        }
        let entry = Entry {
            source: source.to_owned(),
            format,
            payload,
        };
        if entry.weight() <= self.capacity {
            let mut cache = self.cache.lock().unwrap();
            while cache.used + entry.weight() > self.capacity {
                cache.used -= cache.entries.pop_front().unwrap().weight();
            }
            cache.used += entry.weight();
            cache.entries.push_back(entry);
        }
        Ok(result)
    }
}
