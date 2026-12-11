use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A scan waiting for upload: the image next to this metadata, both named by the scan id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pending {
    pub scan_id: String,
    pub taken_at: DateTime<Utc>,
    pub trigger: String,
    pub command_id: Option<u64>,
    pub extension: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default = "Utc::now")]
    pub next_at: DateTime<Utc>,
}

impl Pending {
    pub fn mime(&self) -> &'static str {
        if self.extension == "png" {
            "image/png"
        } else {
            "image/jpeg"
        }
    }
}

/// Scans on disk until the server has them, so nothing is lost to a network outage or a restart.
pub struct Queue {
    dir: PathBuf,
    max: usize,
}

const MAX_DELAY_SECS: i64 = 3600;

impl Queue {
    pub fn open(dir: &Path, max: usize) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            max,
        })
    }

    fn meta_path(&self, scan_id: &str) -> PathBuf {
        self.dir.join(format!("{scan_id}.json"))
    }

    pub fn image_path(&self, p: &Pending) -> PathBuf {
        self.dir.join(format!("{}.{}", p.scan_id, p.extension))
    }

    /// The image goes first and the metadata last, so a half-written entry is never picked up.
    pub fn push(&self, p: &Pending, image: &[u8]) -> anyhow::Result<()> {
        if self.len() >= self.max {
            anyhow::bail!("upload queue is full ({} scans)", self.max);
        }
        std::fs::write(self.image_path(p), image)?;
        self.write_meta(p)
    }

    fn write_meta(&self, p: &Pending) -> anyhow::Result<()> {
        let tmp = self.dir.join(format!("{}.json.tmp", p.scan_id));
        std::fs::write(&tmp, serde_json::to_vec(p)?)?;
        std::fs::rename(&tmp, self.meta_path(&p.scan_id))?;
        Ok(())
    }

    pub fn all(&self) -> Vec<Pending> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut items: Vec<Pending> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .filter_map(|p| std::fs::read(&p).ok())
            .filter_map(|b| serde_json::from_slice(&b).ok())
            .collect();
        items.sort_by_key(|p| p.taken_at);
        items
    }

    pub fn len(&self) -> usize {
        self.all().len()
    }

    pub fn due(&self, now: DateTime<Utc>) -> Vec<Pending> {
        self.all()
            .into_iter()
            .filter(|p| p.next_at <= now)
            .collect()
    }

    pub fn remove(&self, p: &Pending) {
        let _ = std::fs::remove_file(self.meta_path(&p.scan_id));
        let _ = std::fs::remove_file(self.image_path(p));
    }

    /// Exponential backoff: 30 s, 1 min, 2 min … capped at an hour.
    pub fn postpone(&self, p: &Pending, now: DateTime<Utc>) -> anyhow::Result<Pending> {
        let mut next = p.clone();
        next.attempts = p.attempts.saturating_add(1);
        let delay = (30i64 << next.attempts.min(10).saturating_sub(1)).min(MAX_DELAY_SECS);
        next.next_at = now + chrono::Duration::seconds(delay);
        self.write_meta(&next)?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(id: &str) -> Pending {
        Pending {
            scan_id: id.into(),
            taken_at: Utc::now(),
            trigger: "lid".into(),
            command_id: None,
            extension: "jpg".into(),
            attempts: 0,
            next_at: Utc::now(),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rooms-client-{name}-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn survives_reopen_and_removes_both_files() -> anyhow::Result<()> {
        let dir = temp_dir("reopen");
        let q = Queue::open(&dir, 10)?;
        let p = pending("a");
        q.push(&p, b"img")?;

        let q = Queue::open(&dir, 10)?;
        assert_eq!(q.all(), vec![p.clone()]);
        q.remove(&p);
        assert_eq!(q.len(), 0);
        assert!(!q.image_path(&p).exists());
        Ok(())
    }

    #[test]
    fn backoff_grows_and_hides_until_due() -> anyhow::Result<()> {
        let dir = temp_dir("backoff");
        let q = Queue::open(&dir, 10)?;
        let now = Utc::now();
        let p = pending("b");
        q.push(&p, b"img")?;

        let once = q.postpone(&p, now)?;
        assert_eq!((once.next_at - now).num_seconds(), 30);
        let twice = q.postpone(&once, now)?;
        assert_eq!((twice.next_at - now).num_seconds(), 60);
        assert!(q.due(now).is_empty());
        assert_eq!(q.due(now + chrono::Duration::seconds(61)).len(), 1);

        let mut many = twice;
        for _ in 0..20 {
            many = q.postpone(&many, now)?;
        }
        assert_eq!((many.next_at - now).num_seconds(), MAX_DELAY_SECS);
        Ok(())
    }

    #[test]
    fn refuses_past_the_limit() -> anyhow::Result<()> {
        let dir = temp_dir("limit");
        let q = Queue::open(&dir, 1)?;
        q.push(&pending("c"), b"img")?;
        assert!(q.push(&pending("d"), b"img").is_err());
        Ok(())
    }
}
