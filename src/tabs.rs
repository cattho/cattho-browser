//! Modelo de pestañas y su ciclo de vida.
//!
//! Idea central de Cattho: una pestaña es un enum con tres estados posibles.
//! - `Active`: tiene una `WebView` viva y visible (solo puede haber una en todo el navegador).
//! - `Background`: conserva su `WebView` viva pero oculta. Solo se usa como excepción para
//!   pestañas que están reproduciendo audio/video, para que el cambio de pestaña no los pause.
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
/// `Background` es la única excepción controlada: mantiene la WebView viva mientras hay medios.
pub enum TabState {
    Active {
        webview: WebView,
        view: ViewId,
        url: String,
        title: String,
    },
    Background {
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
    /// `true` mientras el script monitor detecta audio/video reproduciéndose.
    pub media_playing: bool,
}

impl Tab {
    pub fn url(&self) -> &str {
        match &self.state {
            TabState::Active { url, .. }
            | TabState::Background { url, .. }
            | TabState::Sleeping { url, .. } => url,
        }
    }

    pub fn title(&self) -> &str {
        match &self.state {
            TabState::Active { title, .. }
            | TabState::Background { title, .. }
            | TabState::Sleeping { title, .. } => title,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.state, TabState::Active { .. })
    }

    pub fn is_background(&self) -> bool {
        matches!(self.state, TabState::Background { .. })
    }

    pub fn is_sleeping(&self) -> bool {
        matches!(self.state, TabState::Sleeping { .. })
    }

    pub fn is_alive(&self) -> bool {
        !self.is_sleeping()
    }

    pub fn webview(&self) -> Option<&WebView> {
        match &self.state {
            TabState::Active { webview, .. } | TabState::Background { webview, .. } => {
                Some(webview)
            }
            TabState::Sleeping { .. } => None,
        }
    }

    /// Id de la WebView actual; `None` si está dormida.
    pub fn view_id(&self) -> Option<ViewId> {
        match &self.state {
            TabState::Active { view, .. } | TabState::Background { view, .. } => Some(*view),
            TabState::Sleeping { .. } => None,
        }
    }

    pub fn set_url(&mut self, new_url: String) {
        match &mut self.state {
            TabState::Active { url, .. }
            | TabState::Background { url, .. }
            | TabState::Sleeping { url, .. } => *url = new_url,
        }
    }

    pub fn set_title(&mut self, new_title: String) {
        match &mut self.state {
            TabState::Active { title, .. }
            | TabState::Background { title, .. }
            | TabState::Sleeping { title, .. } => *title = new_title,
        }
    }

    /// Pasa la pestaña de visible a viva-oculta sin destruir la WebView.
    pub fn hide(&mut self) -> bool {
        if !self.is_active() {
            return false;
        }
        let placeholder = TabState::Sleeping {
            url: String::new(),
            title: String::new(),
        };
        let TabState::Active {
            webview,
            view,
            url,
            title,
        } = std::mem::replace(&mut self.state, placeholder)
        else {
            return false;
        };
        self.state = TabState::Background {
            webview,
            view,
            url,
            title,
        };
        true
    }

    /// Vuelve a mostrar una pestaña que estaba viva en segundo plano.
    pub fn show(&mut self) -> bool {
        if !self.is_background() {
            return false;
        }
        let placeholder = TabState::Sleeping {
            url: String::new(),
            title: String::new(),
        };
        let TabState::Background {
            webview,
            view,
            url,
            title,
        } = std::mem::replace(&mut self.state, placeholder)
        else {
            return false;
        };
        self.state = TabState::Active {
            webview,
            view,
            url,
            title,
        };
        true
    }

    /// Duerme la pestaña: sustituye cualquier estado vivo por `Sleeping { url, title }`.
    ///
    /// La WebView antigua se dropea aquí mismo; `wry` se encarga de destruir el control nativo
    /// (WebView2 / WebKitGTK), que es lo que realmente libera la RAM.
    pub fn sleep(&mut self) {
        if !self.is_sleeping() {
            let url = self.url().to_owned();
            let title = self.title().to_owned();
            self.state = TabState::Sleeping { url, title };
        }
        // Una pestaña dormida nunca está cargando ni reproduciendo medios.
        self.loading = false;
        self.media_playing = false;
    }
}

/// Resultado de cerrar una pestaña, para que `App` sepa si debe activar otra.
pub enum CloseResult {
    /// Se cerró la pestaña activa; `next` es la vecina que debería despertar (si queda alguna).
    Active { next: Option<TabId> },
    /// Se cerró una pestaña dormida o en segundo plano; la activa no cambia.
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
            media_playing: false,
        });
    }

    /// Instala una WebView recién creada como pestaña activa.
    ///
    /// Si `id` ya existía (dormida o en segundo plano), la reemplaza. El llamador debe haber
    /// dormido o pasado a segundo plano la activa anterior (`sleep_active`/`background_active`).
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
            tab.media_playing = false;
        } else {
            self.tabs.push(Tab {
                id,
                state,
                loading: true,
                media_playing: false,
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

    /// Pasa la pestaña activa a segundo plano sin destruir su WebView (medios reproduciéndose).
    pub fn background_active(&mut self) -> Option<TabId> {
        let id = self.active?;
        self.active = None;
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.hide();
        }
        Some(id)
    }

    /// Vuelve a activar una pestaña que estaba viva en segundo plano.
    pub fn activate_background(&mut self, id: TabId) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        if !tab.show() {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// Duerme una pestaña concreta (activa o en segundo plano). Devuelve `true` si estaba viva.
    pub fn sleep_tab(&mut self, id: TabId) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        let was_alive = tab.is_alive();
        tab.sleep();
        if self.active == Some(id) {
            self.active = None;
        }
        was_alive
    }

    /// Número de pestañas vivas en segundo plano, sin contar la que se está recuperando.
    pub fn background_count_except(&self, protect: Option<TabId>) -> usize {
        self.tabs
            .iter()
            .filter(|tab| tab.is_background() && Some(tab.id) != protect)
            .count()
    }

    /// Duerme la pestaña viva en segundo plano más antigua (la primera en la lista)
    /// para respetar el límite de fondos sin disparar la RAM. Nunca elige la protegida
    /// (la que el usuario acaba de elegir para volver a mostrarla); si solo queda ella,
    /// devuelve `None`.
    pub fn sleep_oldest_background_except(&mut self, protect: Option<TabId>) -> Option<TabId> {
        let tab = self
            .tabs
            .iter_mut()
            .find(|tab| tab.is_background() && Some(tab.id) != protect)?;
        tab.sleep();
        Some(tab.id)
    }

    /// Duerme las pestañas que están en segundo plano y ya no reproducen medios, salvo
    /// la protegida. Se llama al cambiar de pestaña: así una pestaña de música pausada
    /// libera su WebView.
    pub fn sleep_idle_background_tabs_except(&mut self, protect: Option<TabId>) -> usize {
        let mut slept = 0;
        for tab in &mut self.tabs {
            if tab.is_background() && !tab.media_playing && Some(tab.id) != protect {
                tab.sleep();
                slept += 1;
            }
        }
        slept
    }

    /// Duerme todas las pestañas que estén vivas en segundo plano. Devuelve cuántas liberó.
    pub fn sleep_background_tabs(&mut self) -> usize {
        let mut slept = 0;
        for tab in &mut self.tabs {
            if tab.is_background() {
                tab.sleep();
                slept += 1;
            }
        }
        slept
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
    tabs.get(removed_index)
        .or_else(|| tabs.last())
        .map(|tab| tab.id)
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
    pub media: bool,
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
            media_playing: false,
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

    #[test]
    fn dormir_una_pestana_libera_medios_y_conserva_url() {
        let mut tab = sleeping(1);
        tab.media_playing = true;
        tab.sleep();
        assert!(!tab.media_playing);
        assert_eq!(tab.url(), "cattho://home");
    }

    #[test]
    fn activar_una_durmiente_como_fondo_falla_sin_webview() {
        let mut manager = TabManager::new();
        let id = manager.reserve_id();
        manager.insert_sleeping(id, "https://example.com/".into(), "Ejemplo".into());
        assert!(!manager.activate_background(id));
        assert_eq!(manager.active_id(), None);
    }

    #[test]
    fn sin_pestanas_vivas_no_hay_fondo_que_dormir() {
        let mut manager = TabManager::new();
        let a = manager.reserve_id();
        manager.insert_sleeping(a, "cattho://home".into(), "Inicio".into());
        assert_eq!(manager.background_count_except(None), 0);
        assert_eq!(manager.sleep_oldest_background_except(None), None);
        assert_eq!(manager.sleep_idle_background_tabs_except(None), 0);
        assert_eq!(manager.sleep_background_tabs(), 0);
        assert_eq!(manager.tabs().len(), 1);
    }
}
