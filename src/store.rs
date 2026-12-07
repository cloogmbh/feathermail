use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::id;
use crate::mail::{self, Envelope, Summary};
use crate::search::{Query, SearchIndex};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "Type", content = "Data", rename_all = "lowercase")]
pub enum Event {
    New(Summary),
    Update(Summary),
    Delete {
        #[serde(rename = "IDs")]
        ids: Vec<String>,
    },
    Truncate,
}

struct Entry {
    summary: Summary,
    index: SearchIndex,
    envelope: Envelope,
    /// `None` when the raw source lives on disk.
    raw: Option<Arc<[u8]>>,
}

/// Sidecar file next to each persisted `<id>.eml`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Meta {
    created: u64,
    read: bool,
    tags: Vec<String>,
    envelope: Envelope,
}

pub struct Stats {
    pub total: usize,
    pub unread: usize,
    pub tags: BTreeMap<String, usize>,
}

pub struct Message {
    pub summary: Summary,
    pub envelope: Envelope,
    pub raw: Arc<[u8]>,
}

pub struct Store {
    entries: Mutex<VecDeque<Entry>>,
    max: usize,
    dir: Option<PathBuf>,
    events: broadcast::Sender<Event>,
}

impl Store {
    /// Opens the store, loading persisted messages from `dir` when given.
    pub async fn open(max: usize, dir: Option<PathBuf>) -> io::Result<Arc<Self>> {
        let mut entries = VecDeque::new();
        if let Some(dir) = &dir {
            tokio::fs::create_dir_all(dir).await?;
            entries = load(dir).await?;
        }
        let store = Arc::new(Self {
            entries: Mutex::new(entries),
            max,
            dir,
            events: broadcast::channel(256).0,
        });
        store.prune().await;
        Ok(store)
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub fn is_persistent(&self) -> bool {
        self.dir.is_some()
    }

    pub async fn insert(
        &self,
        raw: Vec<u8>,
        envelope: Envelope,
        tags: &[String],
    ) -> io::Result<Summary> {
        let created = id::now_ms();
        let id = id::next(created);
        let (mut summary, index) = mail::summarize(id, &raw, &envelope, created);
        let mut seen: HashSet<String> = summary
            .tags
            .iter()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        for tag in tags {
            if seen.insert(tag.to_ascii_lowercase()) {
                summary.tags.push(tag.clone());
            }
        }
        let raw: Arc<[u8]> = raw.into();
        let in_memory = match &self.dir {
            Some(dir) => {
                write_atomic(&dir.join(format!("{}.eml", summary.id)), &raw).await?;
                write_meta(dir, &summary, &envelope).await?;
                None
            }
            None => Some(raw),
        };
        {
            let mut entries = self.lock();
            let pos = entries.partition_point(|e| e.summary.id < summary.id);
            entries.insert(
                pos,
                Entry {
                    summary: summary.clone(),
                    index,
                    envelope,
                    raw: in_memory,
                },
            );
        }
        self.emit(Event::New(summary.clone()));
        self.prune().await;
        Ok(summary)
    }

    async fn prune(&self) {
        if self.max == 0 {
            return;
        }
        let removed: Vec<String> = {
            let mut entries = self.lock();
            let excess = entries.len().saturating_sub(self.max);
            entries.drain(..excess).map(|e| e.summary.id).collect()
        };
        if !removed.is_empty() {
            self.remove_files(&removed).await;
            self.emit(Event::Delete { ids: removed });
        }
    }

    /// Resolves `latest` to the newest ID and checks that the ID exists.
    pub fn resolve(&self, id: &str) -> Option<String> {
        let entries = self.lock();
        if id.eq_ignore_ascii_case("latest") {
            return entries.back().map(|e| e.summary.id.clone());
        }
        find(&entries, id).map(|i| entries[i].summary.id.clone())
    }

    pub async fn message(&self, id: &str) -> Option<Message> {
        let (summary, envelope, raw) = {
            let entries = self.lock();
            let i = if id.eq_ignore_ascii_case("latest") {
                entries.len().checked_sub(1)?
            } else {
                find(&entries, id)?
            };
            let e = &entries[i];
            (e.summary.clone(), e.envelope.clone(), e.raw.clone())
        };
        let raw = match raw {
            Some(raw) => raw,
            None => {
                let dir = self.dir.as_ref()?;
                tokio::fs::read(dir.join(format!("{}.eml", summary.id)))
                    .await
                    .ok()?
                    .into()
            }
        };
        Some(Message {
            summary,
            envelope,
            raw,
        })
    }

    /// Matching summaries, newest first.
    pub fn search(&self, query: &Query, after_ms: Option<u64>) -> Vec<Summary> {
        self.lock()
            .iter()
            .rev()
            .filter(|e| after_ms.is_none_or(|after| e.summary.created_ms > after))
            .filter(|e| query.matches(&e.summary, &e.index))
            .map(|e| e.summary.clone())
            .collect()
    }

    pub fn matches(&self, id: &str, query: &Query, after_ms: Option<u64>) -> bool {
        let entries = self.lock();
        find(&entries, id).is_some_and(|i| {
            let e = &entries[i];
            after_ms.is_none_or(|after| e.summary.created_ms > after)
                && query.matches(&e.summary, &e.index)
        })
    }

    pub fn stats(&self) -> Stats {
        let entries = self.lock();
        let mut tags = BTreeMap::new();
        for e in entries.iter() {
            for t in &e.summary.tags {
                *tags.entry(t.clone()).or_insert(0) += 1;
            }
        }
        Stats {
            total: entries.len(),
            unread: entries.iter().filter(|e| !e.summary.read).count(),
            tags,
        }
    }

    /// Applies `change` to the given IDs (all when `None`) and persists and announces what changed.
    async fn update(
        &self,
        ids: Option<&[String]>,
        change: impl Fn(&mut Summary) -> bool,
    ) -> Vec<Summary> {
        let changed: Vec<(Summary, Envelope)> = {
            let mut entries = self.lock();
            entries
                .iter_mut()
                .filter(|e| ids.is_none_or(|ids| ids.contains(&e.summary.id)))
                .filter_map(|e| {
                    change(&mut e.summary).then(|| (e.summary.clone(), e.envelope.clone()))
                })
                .collect()
        };
        for (summary, envelope) in &changed {
            if let Some(dir) = &self.dir
                && let Err(err) = write_meta(dir, summary, envelope).await
            {
                eprintln!("feathermail: could not persist {}: {err}", summary.id);
            }
            self.emit(Event::Update(summary.clone()));
        }
        changed.into_iter().map(|(s, _)| s).collect()
    }

    pub async fn set_read(&self, ids: Option<&[String]>, read: bool) -> Vec<Summary> {
        self.update(ids, |s| std::mem::replace(&mut s.read, read) != read)
            .await
    }

    pub async fn set_tags(&self, ids: &[String], tags: &[String]) -> Vec<Summary> {
        let mut tags: Vec<String> = tags
            .iter()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();
        tags.dedup();
        self.update(Some(ids), |s| {
            if s.tags == tags {
                return false;
            }
            s.tags.clone_from(&tags);
            true
        })
        .await
    }

    pub async fn delete(&self, ids: &[String]) -> Vec<String> {
        let removed: Vec<String> = {
            let mut entries = self.lock();
            let mut removed = Vec::new();
            entries.retain(|e| {
                let hit = ids.contains(&e.summary.id);
                if hit {
                    removed.push(e.summary.id.clone());
                }
                !hit
            });
            removed
        };
        if !removed.is_empty() {
            self.remove_files(&removed).await;
            self.emit(Event::Delete {
                ids: removed.clone(),
            });
        }
        removed
    }

    pub async fn clear(&self) -> usize {
        let removed: Vec<String> = self.lock().drain(..).map(|e| e.summary.id).collect();
        self.remove_files(&removed).await;
        self.emit(Event::Truncate);
        removed.len()
    }

    async fn remove_files(&self, ids: &[String]) {
        let Some(dir) = &self.dir else { return };
        for id in ids {
            for ext in ["eml", "json"] {
                let _ = tokio::fs::remove_file(dir.join(format!("{id}.{ext}"))).await;
            }
        }
    }
}

fn find(entries: &VecDeque<Entry>, id: &str) -> Option<usize> {
    entries
        .binary_search_by(|e| e.summary.id.as_str().cmp(id))
        .ok()
}

async fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, data).await?;
    tokio::fs::rename(&tmp, path).await
}

async fn write_meta(dir: &Path, summary: &Summary, envelope: &Envelope) -> io::Result<()> {
    let meta = Meta {
        created: summary.created_ms,
        read: summary.read,
        tags: summary.tags.clone(),
        envelope: envelope.clone(),
    };
    let json = serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?;
    write_atomic(&dir.join(format!("{}.json", summary.id)), &json).await
}

async fn load(dir: &Path) -> io::Result<VecDeque<Entry>> {
    let mut entries = Vec::new();
    let mut read_dir = tokio::fs::read_dir(dir).await?;
    while let Some(item) = read_dir.next_entry().await? {
        let path = item.path();
        if path.extension().is_none_or(|e| e != "eml") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        if !id::is_valid(&id) {
            continue;
        }
        let raw = tokio::fs::read(&path).await?;
        let meta: Option<Meta> = tokio::fs::read(path.with_extension("json"))
            .await
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok());
        let meta = meta.unwrap_or(Meta {
            created: id::now_ms(),
            read: false,
            tags: Vec::new(),
            envelope: Envelope::default(),
        });
        let (mut summary, index) = mail::summarize(id.clone(), &raw, &meta.envelope, meta.created);
        summary.read = meta.read;
        summary.tags = meta.tags;
        id::observe(&id);
        entries.push(Entry {
            summary,
            index,
            envelope: meta.envelope,
            raw: None,
        });
    }
    entries.sort_by(|a, b| a.summary.id.cmp(&b.summary.id));
    Ok(entries.into())
}
