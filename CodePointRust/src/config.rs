use crate::win::wide;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree, Security::Cryptography::*, Storage::FileSystem::*,
};

pub const SECRET_KEYS: [(&str, &str); 4] = [
    ("baidu_secret_key", "baidu_secret_dpapi"),
    ("microsoft_key", "microsoft_key_dpapi"),
    ("ai_api_key", "ai_key_dpapi"),
    ("ocr_space_api_key", "ocr_space_key_dpapi"),
];

#[derive(Clone)]
pub struct Settings {
    pub values: Value,
    pub path: PathBuf,
}

impl Settings {
    pub fn load(override_path: Option<PathBuf>) -> Self {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let custom = override_path.is_some();
        let path = override_path.unwrap_or_else(|| {
            let portable = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf));
            if let Some(folder) = portable.filter(|p| p.join("portable.flag").is_file()) {
                folder.join("data").join("settings-rust.json")
            } else {
                roaming.join("CodePointRust").join("settings.json")
            }
        });
        let legacy = roaming.join("CodePoint").join("settings.json");
        let mut settings = Self {
            values: serde_json::from_str(include_str!("../defaults.json"))
                .expect("embedded defaults"),
            path,
        };
        #[cfg(rapidocr_bundle)]
        settings.set("ocr_engine", "rapidocr");
        let source = if custom || settings.path.exists() {
            settings.path.as_path()
        } else {
            legacy.as_path()
        };
        if let Ok(mut imported) = Self::read(source) {
            settings.merge(&mut imported);
        }
        settings
    }

    pub fn read(path: &Path) -> Result<Value, String> {
        if fs::metadata(path).map_err(|e| e.to_string())?.len() > 4_000_000 {
            return Err("配置文件超过 4 MB".into());
        }
        let input = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut value: Value = serde_json::from_str(input.trim_start_matches('\u{feff}'))
            .map_err(|e| e.to_string())?;
        if value["format"] == "codepoint-settings" {
            value = value["settings"].take();
        }
        if !value.is_object() {
            return Err("配置文件格式无效".into());
        }
        for (key, encrypted) in SECRET_KEYS {
            if let Some(encoded) = value[encrypted].as_str().filter(|s| !s.is_empty()) {
                if let Some(secret) = unprotect(encoded) {
                    value[key] = json!(secret);
                }
            }
            value.as_object_mut().unwrap().remove(encrypted);
        }
        Ok(value)
    }

    pub fn merge(&mut self, source: &mut Value) {
        if let Some(items) = source.as_object_mut() {
            if let Some(previous) = items.remove("translation_engine") {
                if !items.contains_key("translation_engines") {
                    let id = match previous.as_str() {
                        Some("compare") => Some("baidu"),
                        Some(id) if crate::translate::ENGINE_IDS.contains(&id) => Some(id),
                        _ => None,
                    };
                    items.insert(
                        "translation_engines".into(),
                        json!(id.into_iter().collect::<Vec<_>>()),
                    );
                }
            }
            if let Some(Value::Array(engines)) = items.get_mut("translation_engines") {
                engines.retain(|item| {
                    item.as_str()
                        .is_some_and(|id| crate::translate::ENGINE_IDS.contains(&id))
                });
            }

            if let Some(alpha) = items
                .remove("quick_preview_alpha")
                .and_then(|value| value.as_f64())
            {
                if alpha != 0.94
                    && items
                        .get("ai_card_alpha")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.94)
                        == 0.94
                {
                    items.insert("ai_card_alpha".into(), json!(alpha));
                }
                let old_theme = items.get("ai_card_bg").and_then(Value::as_str) == Some("#1B1F27")
                    && items.get("ai_card_fg").and_then(Value::as_str) == Some("#E8ECF4");
                if old_theme {
                    items.remove("ai_card_bg");
                    items.remove("ai_card_fg");
                }
            }
            for (key, value) in std::mem::take(items) {
                let baseline = &self.values[&key];
                if baseline.is_null()
                    || value.is_array() && baseline.is_array()
                    || value.is_boolean() && baseline.is_boolean()
                    || value.is_number() && baseline.is_number()
                    || value.is_string() && baseline.is_string()
                {
                    self.values[&key] = value;
                }
            }
        }
    }
    pub fn text(&self, key: &str) -> &str {
        self.values[key].as_str().unwrap_or("")
    }
    pub fn on(&self, key: &str) -> bool {
        self.values[key].as_bool().unwrap_or(false)
    }
    pub fn number(&self, key: &str) -> f64 {
        self.values[key].as_f64().unwrap_or(0.0)
    }
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.values[key] = value.into();
    }
    pub fn save(&self, export: Option<&Path>) -> Result<(), String> {
        let mut data = self.values.clone();
        for (key, encrypted) in SECRET_KEYS {
            if export.is_none() {
                if let Some(secret) = data[key].as_str().filter(|s| !s.is_empty()) {
                    data[encrypted] = json!(
                        STANDARD.encode(dpapi(secret.as_bytes(), true).ok_or("无法加密密钥")?)
                    );
                }
            }
            data.as_object_mut().unwrap().remove(key);
        }
        if export.is_some() {
            data.as_object_mut().unwrap().remove("screenshot_directory");
            data = json!({"format":"codepoint-settings","version":1,"app":"码点助手","app_version":env!("CARGO_PKG_VERSION"),"settings":data});
        }
        let destination = export.unwrap_or(&self.path);
        if let Some(folder) = destination.parent() {
            fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let temp = destination.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(
            &temp,
            serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if unsafe {
            MoveFileExW(
                wide(&temp.to_string_lossy()).as_ptr(),
                wide(&destination.to_string_lossy()).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            let _ = fs::remove_file(temp);
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

fn unprotect(encoded: &str) -> Option<String> {
    String::from_utf8(dpapi(&STANDARD.decode(encoded).ok()?, false)?).ok()
}

fn dpapi(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    let source = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().ok()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut dest = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    unsafe {
        let result = if protect {
            CryptProtectData(
                &source,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dest,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dest,
            )
        };
        if result == 0 || dest.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(dest.pbData, dest.cbData as usize).to_vec();
        std::ptr::write_bytes(dest.pbData, 0, dest.cbData as usize);
        LocalFree(dest.pbData.cast());
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_update_check_defaults_on_and_preserves_saved_choices() {
        let path = std::env::temp_dir()
            .join(format!("CodePoint-update-{}.json", std::process::id()));
        let load = || Settings::load(Some(path.clone()));
        assert!(load().on("check_update"));
        fs::write(&path, r#"{"ignored_update":"v2.1.1"}"#).unwrap();
        let mut settings = load();
        assert!(settings.on("check_update"));
        for enabled in [true, false] {
            settings.set("check_update", enabled);
            settings.save(None).unwrap();
            settings = load();
            assert_eq!(settings.on("check_update"), enabled);
            assert_eq!(settings.text("ignored_update"), "v2.1.1");
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn quick_input_defaults_and_user_overrides() {
        let mut s = Settings {
            values: serde_json::from_str(include_str!("../defaults.json")).unwrap(),
            path: PathBuf::new(),
        };
        let rules = s.values["quick_actions"].as_array().unwrap();
        assert!(s.on("quick_action_enabled"));
        assert!(rules.iter().all(|r| r["detect_mode"] == "word"));
        let triggers: Vec<_> = rules.iter().map(|r| r["trigger"].as_str().unwrap()).collect();
        assert_eq!(triggers, ["if", "ifelse", "while", "case", "///", "fb", "fc", "{if"]);
        let active: Vec<_> = rules.iter().filter(|r| r["enabled"] == true)
            .map(|r| r["trigger"].as_str().unwrap()).collect();
        assert_eq!(active, ["///", "{if"]);
        let custom = json!([{"trigger":"for","enabled":true,"content":"custom"}]);
        s.merge(&mut json!({
            "quick_actions":custom, "translation_engines":["ai","baidu"],
            "capture_keys_enabled":true, "clipboard_history_hotkey":"Ctrl+Alt+V"
        }));
        assert_eq!(s.values["quick_actions"], custom);
        assert_eq!(s.values["translation_engines"], json!(["ai","baidu"]));
        assert!(s.on("capture_keys_enabled"));
        assert_eq!(s.text("clipboard_history_hotkey"), "Ctrl+Alt+V");
    }

    #[test]
    fn screenshot_defaults_and_legacy_shortcuts() {
        let path =
            std::env::temp_dir().join(format!("CodePoint-capture-{}.json", std::process::id()));
        let fresh = Settings::load(Some(path.clone()));
        assert_eq!(fresh.text("toggle_hotkey"), "Ctrl+Alt+M");
        assert_eq!(fresh.text("clipboard_history_hotkey"), "Alt+V");
        assert_eq!(fresh.text("screenshot_hotkey"), "Ctrl+Shift+A");
        assert_eq!(fresh.text("translation_hotkey"), "Ctrl+Shift+D");
        assert_eq!(fresh.values["translation_engines"], json!(["edge"]));
        assert_eq!(crate::translate::engine_mask(&fresh), 1 << 3);
        assert!(!fresh.on("capture_keys_enabled"));
        assert_eq!(
            fresh.text("ocr_engine"),
            if cfg!(rapidocr_bundle) {
                "rapidocr"
            } else {
                "windows"
            }
        );
        let keys = crate::hotkey_specs(&fresh).unwrap();
        assert!((1..=4).all(|id| keys.iter().any(|k| k.0 == id)));
        assert!(keys.iter().all(|k| k.0 < 6));
        let mut opt_in = fresh.clone();
        opt_in.set("capture_keys_enabled", true);
        let keys = crate::hotkey_specs(&opt_in).unwrap();
        assert!((6..=10).all(|id| keys.iter().any(|k| k.0 == id)));
        fs::write(
            &path,
            r#"{"screenshot_hotkey":"Ctrl+Alt+S","ocr_engine":"windows"}"#,
        )
        .unwrap();
        let migrated = Settings::load(Some(path.clone()));
        assert_eq!(migrated.text("screenshot_hotkey"), "Ctrl+Alt+S");
        assert_eq!(migrated.text("ocr_engine"), "windows");
        assert_eq!(fresh.text("ocr_memory_mode"), "smart");
        assert_eq!(migrated.text("ocr_memory_mode"), "smart");
        let mut saved = migrated.clone();
        for mode in ["release", "performance", "smart"] {
            saved.set("ocr_memory_mode", mode);
            saved.save(None).unwrap();
            assert_eq!(Settings::load(Some(path.clone())).text("ocr_memory_mode"), mode);
        }
        assert!(crate::hotkey_specs(&migrated)
            .unwrap()
            .iter()
            .all(|k| k.0 < 6));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn reads_old_export_and_excludes_secrets() {
        let root = std::env::temp_dir().join(format!("CodePoint-Rust-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        let export = root.join("export.json");
        let mut first = Settings::load(Some(path.clone()));
        first.set("translation_hotkey", "Ctrl+Shift+D");
        first.set("microsoft_key", "temporary-test-secret");
        first.save(None).unwrap();
        assert!(!fs::read_to_string(&path)
            .unwrap()
            .contains("temporary-test-secret"));
        let second = Settings::load(Some(path.clone()));
        assert_eq!(second.text("translation_hotkey"), "Ctrl+Shift+D");
        assert_eq!(second.text("microsoft_key"), "temporary-test-secret");
        second.save(Some(&export)).unwrap();
        let mut third = Settings::load(Some(root.join("fresh.json")));
        third.merge(&mut Settings::read(&export).unwrap());
        assert_eq!(third.text("translation_hotkey"), "Ctrl+Shift+D");
        assert_eq!(third.text("microsoft_key"), "");
        fs::remove_file(path).unwrap();
        fs::remove_file(export).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn folds_legacy_preview_settings_into_shared_panel() {
        let mut settings = Settings {
            values: serde_json::from_str(include_str!("../defaults.json")).unwrap(),
            path: PathBuf::new(),
        };
        settings.merge(&mut json!({
            "quick_preview_alpha": 0.7,
            "ai_card_alpha": 0.94,
            "ai_card_bg": "#1B1F27",
            "ai_card_fg": "#E8ECF4",
        }));
        assert_eq!(settings.number("ai_card_alpha"), 0.7);
        assert_eq!(settings.text("ai_card_bg"), "#F8FAFF");
        assert_eq!(settings.text("ai_insert_mode"), "paste");
        settings.merge(&mut json!({
            "quick_preview_alpha": 0.88,
            "ai_card_alpha": 0.64,
            "ai_card_bg": "#101010"
        }));
        assert_eq!(settings.number("ai_card_alpha"), 0.64);
        assert_eq!(settings.text("ai_card_bg"), "#101010");
    }
    #[test]
    fn migrates_translation_choices_without_enabling_another_service() {
        let mut settings = Settings {
            values: serde_json::from_str(include_str!("../defaults.json")).unwrap(),
            path: PathBuf::new(),
        };
        settings.merge(&mut json!({"translation_engine":"compare"}));
        assert_eq!(settings.values["translation_engines"], json!(["baidu"]));
        settings.merge(&mut json!({"translation_engine":"microsoft"}));
        assert_eq!(crate::translate::engine_mask(&settings), 0);
        settings
            .merge(&mut json!({"translation_engines":["edge","google_web","volc","libre","apertium","edge"]}));
        let mask = crate::translate::engine_mask(&settings);
        assert_eq!(crate::translate::enabled_ids(mask), json!(["edge", "volc"]));
    }
}
