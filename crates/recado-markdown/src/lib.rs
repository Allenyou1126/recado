//! Comment body transformations, independent of storage and HTTP.
mod hast;
mod mdast;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::VecDeque, sync::Mutex};

const OUTPUT_LIMIT: usize = 512 * 1024;
#[derive(Default)]
struct Limited(Vec<u8>);
impl std::io::Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > OUTPUT_LIMIT - self.0.len() {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, RenderError> {
    let mut out = Limited::default();
    serde_json::to_writer(&mut out, value).map_err(|e| {
        if e.is_io() {
            RenderError::Limit
        } else {
            e.into()
        }
    })?;
    Ok(out.0)
}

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
        let payload = match format {
            Format::Markdown => unreachable!(),
            Format::Mdast => encode(&tree)?,
            Format::Hast => encode(&hast::transform(&tree)?)?,
            Format::Html => encode(&hast::transform(&tree)?.html())?,
        };
        let result = serde_json::from_slice(&payload)?;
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

#[cfg(test)]
mod tests {
    #[test]
    fn serialization_rejects_expansion_at_the_exact_boundary() {
        let content = "\"".repeat(262_143);
        assert_eq!(super::encode(&content).unwrap().len(), 524_288);
        assert!(matches!(
            super::encode(&(content + "a")),
            Err(super::RenderError::Limit)
        ));
    }
}
