//! Almacenamiento local mínimo de Cattho (JSON pequeño, sin base de datos).
//!
//! Los datos del usuario viven en una carpeta de configuración del sistema:
//! - Windows: `%APPDATA%\Cattho`
//! - Linux: `$XDG_CONFIG_HOME/cattho` o `~/.config/cattho`
//! - macOS: `~/Library/Application Support/Cattho`
//!
//! Se puede forzar otra carpeta con `CATTHO_DATA_DIR` (útil para modo portable o tests).

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

/// Carpeta donde se guardan `settings.json` y `bookmarks.json`.
pub fn data_dir() -> PathBuf {
    if let Some(custom) = env::var_os("CATTHO_DATA_DIR") {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = env::var_os("APPDATA") {
            if !appdata.is_empty() {
                return PathBuf::from(appdata).join("Cattho");
            }
        }
        if let Some(profile) = env::var_os("USERPROFILE") {
            if !profile.is_empty() {
                return PathBuf::from(profile).join(".cattho");
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Cattho");
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("cattho");
            }
        }
        if let Some(home) = env::var_os("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join(".config").join("cattho");
            }
        }
    }

    PathBuf::from(".cattho")
}

/// Lee un JSON pequeño. Si no existe, está corrupto o no se puede leer, devuelve `None`.
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Guarda un JSON compacto de forma atómica (archivo temporal + renombrado).
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, &bytes)?;
    match fs::rename(&temp_path, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            // En algunos sistemas de archivos el renombrado sobre un archivo existente falla.
            let result = fs::write(path, &bytes);
            let _ = fs::remove_file(&temp_path);
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Sample {
        name: String,
        count: u32,
    }

    #[test]
    fn guarda_y_carga_json_compacto() {
        let dir = env::temp_dir().join(format!("cattho-storage-test-{}", std::process::id()));
        let path = dir.join("sample.json");
        let value = Sample {
            name: "cattho".into(),
            count: 7,
        };

        save_json(&path, &value).expect("debe guardar");
        assert_eq!(load_json::<Sample>(&path), Some(value));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_inexistente_o_corrupto_devuelve_none() {
        let dir = env::temp_dir().join(format!("cattho-storage-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.json");
        assert_eq!(load_json::<Sample>(&missing), None);

        let bad = dir.join("bad.json");
        fs::write(&bad, b"{no es json").unwrap();
        assert_eq!(load_json::<Sample>(&bad), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
