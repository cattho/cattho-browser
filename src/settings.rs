//! Preferencias del usuario (`settings.json`).
//!
//! Solo se guardan booleanos: el archivo pesa unos pocos bytes y se lee una vez al arrancar.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::storage;

fn default_true() -> bool {
    true
}

/// Ajustes de la etapa 1.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Mostrar la barra de marcadores cuando haya marcadores guardados.
    pub show_bookmarks_bar: bool,
    /// Mantener viva (oculta) una pestaña que está reproduciendo audio/video al cambiarla.
    pub keep_media_awake: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_bookmarks_bar: default_true(),
            keep_media_awake: default_true(),
        }
    }
}

impl Settings {
    /// Carga las preferencias; si el archivo no existe o está dañado usa los valores por defecto.
    pub fn load(path: &Path) -> Self {
        storage::load_json(path).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        storage::save_json(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valores_por_defecto_activan_marcadores_y_medios() {
        let settings = Settings::default();
        assert!(settings.show_bookmarks_bar);
        assert!(settings.keep_media_awake);
    }

    #[test]
    fn campos_ausentes_usan_default() {
        let settings: Settings = serde_json::from_str(r#"{"keep_media_awake":false}"#).unwrap();
        assert!(settings.show_bookmarks_bar);
        assert!(!settings.keep_media_awake);
    }

    #[test]
    fn guarda_y_recupera_preferencias() {
        let dir = std::env::temp_dir().join(format!("cattho-settings-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let settings = Settings {
            show_bookmarks_bar: false,
            keep_media_awake: true,
        };
        settings.save(&path).expect("debe guardar");
        assert_eq!(Settings::load(&path), settings);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
