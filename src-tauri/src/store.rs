use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tokio::fs;
use tokio::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AdbDevice {
    pub id: String,
    pub name: String,
    pub ip_address: String,
    pub port: u16,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub pinned: bool,
}

fn default_status() -> String {
    "disconnected".to_string()
}

impl AdbDevice {
    pub fn address(&self) -> String {
        format!("{}:{}", self.ip_address, self.port)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Store {
    #[serde(default)]
    pub devices: Vec<AdbDevice>,
    #[serde(default)]
    pub adb_path: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub scrcpy_bitrate_mbps: Option<u32>,
    #[serde(default)]
    pub scrcpy_turn_screen_off: bool,
    #[serde(default)]
    pub scrcpy_max_size: Option<u32>,
    #[serde(default)]
    pub scrcpy_stay_awake: bool,
    #[serde(default)]
    pub scan_port: Option<u16>,
    #[serde(default)]
    tcpip_port: Option<u16>,
}

impl Store {
    pub fn tcpip_port(&self) -> u16 {
        self.tcpip_port.filter(|p| *p >= 1024).unwrap_or(5555)
    }
}

impl StoreManager {
    pub async fn set_tcpip_port(&self, port: u16) -> Result<(), String> {
        if port < 1024 {
            return Err("TCP/IP port must be 1024–65535".into());
        }
        let mut guard = self.store.lock().await;
        let previous = guard.tcpip_port.replace(port);
        if let Err(e) = self.write_store(&guard).await {
            guard.tcpip_port = previous;
            return Err(e);
        }
        Ok(())
    }
}

pub struct StoreManager {
    pub store: Mutex<Store>,
    path: PathBuf,
}

impl StoreManager {
    pub async fn new() -> Result<Self, String> {
        let data_dir = dirs::data_dir()
            .ok_or("Cannot determine app data directory")?
            .join("adbbar");
        fs::create_dir_all(&data_dir)
            .await
            .map_err(|e| format!("Failed to create data directory: {}", e))?;
        let path = data_dir.join("devices.json");
        let store = Self::load_from(&path).await?;
        Ok(Self {
            store: Mutex::new(store),
            path,
        })
    }

    async fn load_from(path: &PathBuf) -> Result<Store, String> {
        if path.exists() {
            let content = fs::read_to_string(path)
                .await
                .map_err(|e| format!("Failed to read store: {}", e))?;
            let mut store: Store = serde_json::from_str(&content)
                .map_err(|e| format!("Failed to parse store: {}", e))?;
            // Reset all statuses to disconnected on load
            for device in &mut store.devices {
                device.status = default_status();
            }
            Ok(store)
        } else {
            Ok(Store::default())
        }
    }

    pub async fn load(&self) -> Result<Store, String> {
        let store = Self::load_from(&self.path).await?;
        let mut guard = self.store.lock().await;
        *guard = store.clone();
        Ok(store)
    }

    pub async fn save(&self) -> Result<(), String> {
        let guard = self.store.lock().await;
        self.write_store(&guard).await
    }

    async fn write_store(&self, store: &Store) -> Result<(), String> {
        let content = serde_json::to_string_pretty(store)
            .map_err(|e| format!("Failed to serialize store: {}", e))?;
        fs::write(&self.path, content)
            .await
            .map_err(|e| format!("Failed to write store: {}", e))
    }

    pub(crate) async fn merge_import(&self, devices: Vec<AdbDevice>) -> Result<Vec<String>, String> {
        let mut guard = self.store.lock().await;
        let mut merged = guard.clone();
        let mut added = Vec::new();
        for mut device in devices {
            let address = device.address();
            if merged.devices.iter().any(|d| d.address() == address) {
                continue;
            }
            device.id = address.clone();
            device.status = default_status();
            merged.devices.push(device);
            added.push(address);
        }
        if !added.is_empty() {
            self.write_store(&merged).await?;
            *guard = merged;
        }
        Ok(added)
    }

    pub async fn add(&self, device: AdbDevice) -> Result<(), String> {
        let mut guard = self.store.lock().await;
        if guard.devices.iter().any(|d| d.address() == device.address()) {
            return Err(format!("Device {} already exists", device.address()));
        }
        guard.devices.push(device);
        drop(guard);
        self.save().await
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        let mut guard = self.store.lock().await;
        let before = guard.devices.len();
        guard.devices.retain(|d| d.id != id);
        if guard.devices.len() == before {
            return Err(format!("Device {} not found", id));
        }
        drop(guard);
        self.save().await
    }

    pub async fn rename(&self, id: &str, new_name: &str) -> Result<(), String> {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return Err("Device name cannot be empty".to_string());
        }
        let mut guard = self.store.lock().await;
        let device = guard
            .devices
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| format!("Device {} not found", id))?;
        device.name = new_name.to_string();
        drop(guard);
        self.save().await
    }

    pub async fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), String> {
        let mut guard = self.store.lock().await;
        let device = guard
            .devices
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| format!("Device {} not found", id))?;
        device.pinned = pinned;
        drop(guard);
        self.save().await
    }

    pub async fn clear(&self) -> Result<(), String> {
        let mut guard = self.store.lock().await;
        guard.devices.clear();
        drop(guard);
        self.save().await
    }

    pub async fn update_statuses(&self, status_map: &HashMap<String, String>) -> Result<(), String> {
        let mut guard = self.store.lock().await;
        for device in &mut guard.devices {
            let addr = device.address();
            if let Some(status) = status_map.get(&addr) {
                device.status = status.clone();
            } else {
                device.status = "disconnected".to_string();
            }
        }
        drop(guard);
        self.save().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "adbbar-store-test-{}-{}",
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("devices.json")
    }

    fn sample_device() -> AdbDevice {
        AdbDevice {
            id: "192.168.1.5:5555".to_string(),
            name: "Old name".to_string(),
            ip_address: "192.168.1.5".to_string(),
            port: 5555,
            status: default_status(),
            pinned: false,
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn imported_device_recovers_without_restart_and_duplicates_stay_paused() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_store_path("import-recover");
        let dir = path.parent().unwrap();
        let fake = dir.join("adb");
        std::fs::write(&fake, r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
case "$1" in
connect) echo "$2" > online; echo "connected to $2";;
-s) test "$(cat online)" = "$2" && test "$3" = wait-for-device;;
devices) if test -f online; then printf '%s\tdevice\n' "$(cat online)"; fi;;
disconnect) rm -f online;; *) exit 1;; esac
"#).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
        let adb = crate::adb::AdbService::new(Some(fake.to_str().unwrap().into()));
        let manager = StoreManager { store: Mutex::new(Store::default()), path: path.clone() };
        let d = sample_device();
        let addr = d.address();
        assert_eq!(crate::import_saved_devices(&manager, &adb, vec![d.clone(), d.clone()]).await.unwrap(), 1);
        assert!(adb.recover(&addr, None).await);
        assert_eq!(adb.get_devices().await.unwrap()[&addr], "connected");
        adb.disconnect(&addr).await.unwrap();
        assert_eq!(crate::import_saved_devices(&manager, &adb, vec![d]).await.unwrap(), 0);
        assert!(!adb.recover(&addr, None).await);
        assert!(adb.get_devices().await.unwrap().is_empty());
        assert_eq!(StoreManager::load_from(&path).await.unwrap().devices.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn failed_import_does_not_register_or_modify_devices() {
        let path = temp_store_path("import-fail");
        let manager = StoreManager { store: Mutex::new(Store::default()), path: path.join("missing/devices.json") };
        let adb = crate::adb::AdbService::new(Some("unused".into()));
        let d = sample_device();
        let addr = d.address();
        assert!(crate::import_saved_devices(&manager, &adb, vec![d]).await.is_err());
        assert!(manager.store.lock().await.devices.is_empty());
        assert!(!adb.recover(&addr, None).await);
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn rename_updates_and_persists() {
        let path = temp_store_path("rename-ok");
        let manager = StoreManager {
            store: Mutex::new(Store::default()),
            path: path.clone(),
        };
        manager.add(sample_device()).await.unwrap();

        manager.rename("192.168.1.5:5555", "  Pixel 8  ").await.unwrap();

        let persisted = StoreManager::load_from(&path).await.unwrap();
        assert_eq!(persisted.devices.len(), 1);
        assert_eq!(persisted.devices[0].name, "Pixel 8");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn rename_rejects_unknown_id_and_blank_name() {
        let path = temp_store_path("rename-err");
        let manager = StoreManager {
            store: Mutex::new(Store::default()),
            path: path.clone(),
        };
        manager.add(sample_device()).await.unwrap();

        assert!(manager.rename("10.0.0.9:5555", "x").await.is_err());
        assert!(manager.rename("192.168.1.5:5555", "   ").await.is_err());

        let guard = manager.store.lock().await;
        assert_eq!(guard.devices[0].name, "Old name");
        drop(guard);
        let persisted = StoreManager::load_from(&path).await.unwrap();
        assert_eq!(persisted.devices[0].name, "Old name");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn set_pinned_updates_and_persists() {
        let path = temp_store_path("pin");
        let manager = StoreManager {
            store: Mutex::new(Store::default()),
            path: path.clone(),
        };
        manager.add(sample_device()).await.unwrap();

        manager.set_pinned("192.168.1.5:5555", true).await.unwrap();
        assert!(manager.set_pinned("missing:1", true).await.is_err());

        let persisted = StoreManager::load_from(&path).await.unwrap();
        assert!(persisted.devices[0].pinned);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn load_from_tolerates_missing_new_fields() {
        // devices.json written by an older app version (no pinned / options).
        let path = temp_store_path("legacy");
        std::fs::write(
            &path,
            r#"{"devices":[{"id":"10.0.0.2:5555","name":"Legacy","ip_address":"10.0.0.2","port":5555}]}"#,
        )
        .unwrap();
        let store = StoreManager::load_from(&path).await.unwrap();
        assert_eq!(store.devices.len(), 1);
        assert_eq!(store.devices[0].name, "Legacy");
        assert!(!store.devices[0].pinned);
        assert_eq!(store.devices[0].status, "disconnected");
        assert!(store.scan_port.is_none());
        assert_eq!(store.tcpip_port(), 5555);
        let manager = StoreManager { store: Mutex::new(store), path: path.clone() };
        manager.set_tcpip_port(65535).await.unwrap();
        assert!(manager.set_tcpip_port(1023).await.is_err());
        assert_eq!(StoreManager::load_from(&path).await.unwrap().tcpip_port(), 65535);
        let _ = std::fs::remove_file(&path);
    }
}
