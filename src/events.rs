//! Eventos que viajan desde callbacks de WebView/JS hacia el bucle principal de la app.
//!
//! `tao` permite enviar un tipo propio (`UserEvent`) al event loop mediante `EventLoopProxy`.
//! Así los callbacks de `wry` (que son closures) no necesitan poseer la app: solo emiten eventos.

use serde::Deserialize;

use crate::tabs::TabId;

/// Identificador de una instancia concreta de WebView de contenido.
///
/// Cada vez que se crea una WebView se incrementa. Los callbacks llevan este id para que
/// `App` descarte eventos tardíos de una WebView que ya fue destruida (p. ej. al dormir la pestaña).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewId(pub u64);

/// Fase de carga notificada por el WebView.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadPhase {
    Started,
    Finished,
}

/// Comandos que la barra de interfaz (HTML/JS) envía a Rust por IPC.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    /// La UI ya cargó y puede recibir el primer snapshot de estado.
    Ready,
    Navigate { url: String },
    NewTab,
    CloseTab { id: u64 },
    SelectTab { id: u64 },
    Back,
    Forward,
    Reload,
    // Controles de la ventana sin barra de título nativa.
    Minimize,
    ToggleMaximize,
    CloseWindow,
    /// Inicia el arrastre nativo de la ventana desde la zona vacía de la barra de pestañas.
    DragWindow,
}

/// Eventos que entran al event loop de `tao`.
#[derive(Debug)]
pub enum UserEvent {
    /// Mensaje crudo recibido por IPC desde la WebView de la barra (la única con IPC).
    UiMessage(String),

    // --- Callbacks de la WebView de contenido activa ---
    PageTitle {
        tab_id: TabId,
        view_id: ViewId,
        title: String,
    },
    PageLoad {
        tab_id: TabId,
        view_id: ViewId,
        phase: LoadPhase,
        url: String,
    },
    /// La página intentó abrir una ventana nueva (`window.open`, `target="_blank"`).
    NewWindow {
        tab_id: TabId,
        view_id: ViewId,
        url: String,
    },
    /// La cadena de red bloqueó una navegación iniciada desde la página.
    Blocked {
        tab_id: TabId,
        view_id: ViewId,
        attempted_url: String,
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::UiCommand;

    /// La barra JS envía estos nombres exactos; si cambian, los botones dejan de responder.
    #[test]
    fn comandos_de_ventana_se_deserializan() {
        let minimize: UiCommand = serde_json::from_str(r#"{"type":"minimize"}"#).unwrap();
        assert!(matches!(minimize, UiCommand::Minimize));

        let toggle: UiCommand = serde_json::from_str(r#"{"type":"toggle_maximize"}"#).unwrap();
        assert!(matches!(toggle, UiCommand::ToggleMaximize));

        let close: UiCommand = serde_json::from_str(r#"{"type":"close_window"}"#).unwrap();
        assert!(matches!(close, UiCommand::CloseWindow));

        let drag: UiCommand = serde_json::from_str(r#"{"type":"drag_window"}"#).unwrap();
        assert!(matches!(drag, UiCommand::DragWindow));
    }
}
