//! Modelo de pestañas y su ciclo de vida.
//!
//! Idea central de Cattho: una pestaña es un enum con dos estados posibles.
//! - `Active`: tiene una `WebView` viva (solo puede haber una en todo el navegador).
//! - `Sleeping`: la WebView ya fue destruida; solo se conservan URL y título.
//!
//! `TabManager` no sabe crear WebViews ni habla con la red: solo aplica transiciones de estado.
//! Esa separación mantiene este módulo testeable y fácil de auditar.

use serde::Serialize;
use wry::WebView;

use crate::events::ViewId;

/// Identificador estable de pestaña (no se reutiliza durante la sesión).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct TabId(pub u64);

/// Estado de una pestaña.
///
/// `Sleeping` guarda únicamente dos `String` (URL y título): ningún recurso del motor WebView.
pub enum TabState {
    Active {
        webview: WebView,
        view: ViewId,
        url: String,
        title: String,
    },
    Sleeping {
        url: String,
        title: String,
    },
}

/// Una pestaña y sus metadatos mínimos.
pub struct Tab {
    pub id: TabId,
    pub state: TabState,
    pub loading: bool,
}

impl Tab {
    pub fn url(&self) -> &str {
        match &self.state {
            TabState::Active { url, .. } | TabState::Sleeping { url, .. } => url,
        }
    }

    pub fn title(&self) -> &str {
        match &self.state {
            TabState::Active { title, .. } | TabState::Sleeping { title, .. } => title,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.state, TabState::Active { .. })
    }

    pub fn is_sleeping(&self) -> bool {
        matches!(self.state, TabState::Sleeping { .. })
    }

    pub fn webview(&self) -> Option<&WebView> {
        match &self.state {
            TabState::Active { webview, .. } => Some(webview),
            TabState::Sleeping { .. } => None,
        }
    }

    /// Id de la WebView actual; `None` si está dormida.
    pub fn view_id(&self) -> Option<ViewId> {
        match &self.state {
            TabState::Active { view, .. } => Some(*view),
            TabState::Sleeping { .. } => None,
        }
    }

    pub fn set_url(&mut self, new_url: String) {
        match &mut self.state {
            TabState::Active { url, .. } | TabState::Sleeping { url, .. } => *url = new_url,
        }
    }

    pub fn set_title(&mut self, new_title: String) {
        match &mut self.state {
            TabState::Active { title, .. } | TabState::Sleeping { title, .. } => *title = new_title,
        }
    }

    /// Duerme la pestaña: sustituye `Active { webview, .. }` por `Sleeping { url, title }`.
    ///
    /// La WebView antigua se dropea aquí mismo; `wry` se encarga de destruir el control nativo
    /// (WebView2 / WebKitGTK), que es lo que realmente libera la RAM.
    pub fn sleep(&mut self) {
        if !self.is_active() {
            return;
        }
        let url = self.url().to_owned();
        let title = self.title().to_owned();
        self.state = TabState::Sleeping { url, title };
        self.loading = false;
    }
}

/// Resultado de cerrar una pestaña, para que `App` sepa si debe activar otra.
pub enum CloseResult {
    /// Se cerró la pestaña activa; `next` es la vecina que debería despertar (si queda alguna).
    Active { next: Option<TabId> },
    /// Se cerró una pestaña dormida; la activa no cambia.
    Background,
}

/// Lista de pestañas + cuál está activa. Invariante: como máximo una `Tab` está en `Active`.
pub struct TabManager {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    next_id: u64,
}

impl TabManager {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            next_id: 1,
        }
    }

    /// Reserva un id nuevo. No inserta la pestaña; eso lo hace `install_active` tras crear la WebView.
    pub fn reserve_id(&mut self) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Inserta una pestaña durmiente (útil para tests o para futuras aperturas en segundo plano).
    #[allow(dead_code)]
    pub fn insert_sleeping(&mut self, id: TabId, url: String, title: String) {
        self.tabs.push(Tab {
            id,
            state: TabState::Sleeping { url, title },
            loading: false,
        });
    }

    /// Instala una WebView recién creada como pestaña activa.
    ///
    /// Si `id` ya existía dormida, la despierta reemplazando su estado.
    /// El llamador debe haber dormido antes la pestaña activa anterior (`sleep_active`).
    pub fn install_active(
        &mut self,
        id: TabId,
        webview: WebView,
        view: ViewId,
        url: String,
        title: String,
    ) {
        let state = TabState::Active {
            webview,
            view,
            url,
            title,
        };
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.state = state;
            tab.loading = true;
        } else {
            self.tabs.push(Tab {
                id,
                state,
                loading: true,
            });
        }
        self.active = Some(id);
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn active(&self) -> Option<&Tab> {
        let id = self.active?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab> {
        let id = self.active?;
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn active_webview(&self) -> Option<&WebView> {
        self.active().and_then(Tab::webview)
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Duerme la pestaña activa (si existe) y devuelve su id.
    ///
    /// Es el punto exacto donde se libera la RAM de la pestaña que deja de estar visible.
    pub fn sleep_active(&mut self) -> Option<TabId> {
        let id = self.active?;
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.sleep();
        }
        self.active = None;
        Some(id)
    }

    /// Elimina una pestaña. Si era la activa, calcula la vecina (derecha o, si no hay, izquierda).
    pub fn remove(&mut self, id: TabId) -> Option<CloseResult> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        let was_active = self.active == Some(id);
        let removed = self.tabs.remove(index);

        if was_active {
            self.active = None;
            // `removed` (y su WebView, si estaba activa) se destruye al salir de esta función.
            drop(removed);
            let next = next_tab_after_removal(&self.tabs, index);
            Some(CloseResult::Active { next })
        } else {
            drop(removed);
            Some(CloseResult::Background)
        }
    }
}

/// Elige la pestaña que queda en el índice recién liberado (la de la derecha) o, si no hay,
/// la última de la izquierda. Se separa de `remove` para poder probarlo sin WebViews reales.
fn next_tab_after_removal(tabs: &[Tab], removed_index: usize) -> Option<TabId> {
    tabs.get(removed_index).or_else(|| tabs.last()).map(|tab| tab.id)
}

/// Vista serializable de una pestaña para la barra de UI (nunca expone la WebView).
#[derive(Debug, Serialize)]
pub struct TabView {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub active: bool,
    pub sleeping: bool,
    pub loading: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleeping(id: u64) -> Tab {
        Tab {
            id: TabId(id),
            state: TabState::Sleeping {
                url: "cattho://home".into(),
                title: "prueba".into(),
            },
            loading: false,
        }
    }

    #[test]
    fn cerrar_la_del_medio_elige_la_vecina_derecha() {
        let mut tabs = vec![sleeping(1), sleeping(2), sleeping(3)];
        // Al quitar el índice 1 queda [1, 3]; el índice 1 apunta ahora a la vecina derecha.
        tabs.remove(1);
        assert_eq!(next_tab_after_removal(&tabs, 1), Some(TabId(3)));

        // Si se cierra la última, se elige la de la izquierda.
        tabs.pop();
        assert_eq!(next_tab_after_removal(&tabs, 1), Some(TabId(1)));
        assert_eq!(next_tab_after_removal(&[], 0), None);
    }

    #[test]
    fn cerrar_una_durmiente_no_cambia_la_activa() {
        let mut manager = TabManager::new();
        let a = manager.reserve_id();
        let b = manager.reserve_id();
        manager.insert_sleeping(a, "cattho://home".into(), "A".into());
        manager.insert_sleeping(b, "https://example.com/".into(), "B".into());
        assert!(matches!(manager.remove(a), Some(CloseResult::Background)));
        assert_eq!(manager.tabs().len(), 1);
        assert_eq!(manager.get(b).map(|tab| tab.title()), Some("B"));
    }
}
