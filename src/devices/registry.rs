use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Model;

/// A device this desk paired once: kept until someone presses "Forget".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Remembered {
    pub uid: String,
    pub model: String,
    pub key: String,
    pub name: String,
    pub added_at: chrono::DateTime<chrono::Utc>,
}

impl Remembered {
    pub fn new(model: &Model, key: &str) -> Self {
        Self {
            uid: uuid::Uuid::new_v4().to_string(),
            model: model.id.into(),
            key: key.into(),
            name: model.name.into(),
            added_at: chrono::Utc::now(),
        }
    }
}

/// The paired devices, and whether there was no list yet (a first start of this version).
pub fn load(file: &Path) -> (Vec<Remembered>, bool) {
    match std::fs::read_to_string(file) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(list) => (list, false),
            Err(e) => {
                tracing::error!("paired devices unreadable, starting empty: {e}");
                (Vec::new(), false)
            }
        },
        Err(_) => (Vec::new(), true),
    }
}

pub fn save(file: &Path, list: &[Remembered]) -> anyhow::Result<()> {
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
    std::fs::rename(tmp, file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_round_trip_and_tells_a_first_start() {
        let dir = std::env::temp_dir().join(format!("rc-devices-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("devices.json");
        assert!(load(&file).1);
        let one = Remembered::new(&crate::devices::catalog::PLUSTEK_X50, "SN1");
        save(&file, std::slice::from_ref(&one)).unwrap();
        let (list, fresh) = load(&file);
        assert!(!fresh);
        assert_eq!(list[0].uid, one.uid);
        std::fs::remove_dir_all(dir).ok();
    }
}
