//! `App`: orquesta ventana, barra, pestañas, cadena de red y eventos.
//!
//! Toda la mutación de estado ocurre en el hilo principal, dentro del callback del event loop
//! de `tao`. Los callbacks de las WebViews solo envían `UserEvent`; la barra solo envía
//! `UiCommand` por IPC. Así no hay locks alrededor de `App` ni carreras entre pestañas.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Window, WindowBuilder};
use url::Url;
use wry::{Rect, WebView};

use crate::bookmarks::{self, Bookmark, ImportSummary};
use crate::events::{LoadPhase, UiCommand, UserEvent, ViewId};
use crate::network::blocker::default_blocklist;
use crate::network::input::{resolve_input, InputError};
use crate::network::{BlockReason, NetworkPipeline, Verdict};
use crate::pages::{LocalPage, PageCache};
use crate::platform::{self, Layer};
use crate::protocol::normalize_display_url;
use crate::settings::Settings;
use crate::storage;
use crate::tabs::{CloseResult, TabId, TabManager, TabView};
use crate::webview;

/// Altura lógica base de la barra superior: 34 px (pestañas) + 42 px (navegación) + 2 px (carga).
/// El CSS de `ui/` usa exactamente estas medidas.
pub const TOOLBAR_BASE_HEIGHT_LOGICAL: f64 = 78.0;
/// Altura lógica de la barra de marcadores cuando está visible.
pub const BOOKMARKS_BAR_HEIGHT_LOGICAL: f64 = 28.0;

const HOME_URL: &str = "cattho://home";
const HOME_TITLE: &str = "Nueva pestaña";
const BLOCKED_TITLE: &str = "Navegación bloqueada";
const MAX_TITLE_CHARS: usize = 160;
/// Máximo de pestañas que reproducen medios y siguen vivas-ocultas a la vez.
/// Es una excepción controlada a la norma de dos WebViews: más de dos dispara la RAM.
const MAX_BACKGROUND_TABS: usize = 2;

/// Arranca la ventana y el bucle de eventos. No retorna mientras la app esté viva.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // `tao` infiere el tipo de evento de usuario a partir del builder:
    // todo callback de WebView enviará `UserEvent` a este event loop.
    #[cfg(target_os = "linux")]
    let event_loop = {
        use tao::platform::unix::EventLoopBuilderExtUnix;
        let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
        // Mismo app_id que assets/linux/cattho-browser.desktop: asocia ventana e icono en Wayland.
        builder.with_app_id("cattho-browser");
        builder.build()
    };
    #[cfg(not(target_os = "linux"))]
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();

    let window_builder = WindowBuilder::new()
        .with_title("Cattho")
        .with_decorations(false)
        .with_maximized(true)
        // Oculta hasta tener la barra y la pestaña inicial creadas: evita ver la ventana
        // vacía (blanca) durante los primeros milisegundos del arranque.
        .with_visible(false)
        .with_inner_size(LogicalSize::new(1180.0, 780.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .with_window_icon(window_icon());

    // En Windows el icono del título (pequeño) y el de la barra de tareas (grande) van por separado.
    #[cfg(target_os = "windows")]
    let window_builder = {
        use tao::platform::windows::WindowBuilderExtWindows;
        window_builder.with_taskbar_icon(taskbar_icon())
    };

    let window = window_builder.build(&event_loop)?;

    // En Linux crea el gtk::Fixed; en Windows/macOS es un tipo vacío.
    let layer = platform::create_layer(&window);
    let proxy = event_loop.create_proxy();

    // Infraestructura compartida entre la app y los callbacks de las WebViews.
    let page_cache = Arc::new(PageCache::new());
    let pipeline = Arc::new(NetworkPipeline::new(
        default_blocklist(),
        Arc::clone(&page_cache),
    ));

    // Preferencias y marcadores: dos JSON diminutos en la carpeta de datos del usuario.
    let data_dir = storage::data_dir();
    let settings_path = data_dir.join("settings.json");
    let bookmarks_path = data_dir.join("bookmarks.json");
    let settings = Settings::load(&settings_path);
    let bookmarks = bookmarks::load(&bookmarks_path);

    // La barra se crea una sola vez y vive hasta cerrar la aplicación.
    let initial_height =
        toolbar_height_logical(settings.show_bookmarks_bar && !bookmarks.is_empty());
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar = webview::build_toolbar(
        &window,
        &layer,
        toolbar_bounds(size, scale, initial_height),
        proxy.clone(),
    )?;

    let last_maximized = Cell::new(window.is_maximized());
    let mut app = App {
        // Orden de campos pensado para el drop: primero las WebViews (pestañas y barra),
        // después la ventana. Así ningún WebView sobrevive a su ventana.
        tabs: TabManager::new(),
        toolbar,
        layer,
        window,
        pipeline,
        page_cache,
        proxy,
        next_view_id: 1,
        close_requested: false,
        last_maximized,
        bookmarks,
        bookmarks_path,
        settings,
        settings_path,
        toolbar_height: Cell::new(initial_height),
        bookmarks_rev: 1,
        sent_bookmarks_rev: Cell::new(0),
        overlay_open: false,
        notice: String::new(),
        notice_id: 0,
    };

    // Pestaña inicial: `cattho://home`.
    app.open_initial_tab()?;
    // Ya existen barra y contenido con fondo oscuro: mostrar la ventana.
    app.window.set_visible(true);

    // `tao::EventLoop::run` nunca retorna; el tipo `!` encaja con el Result de `run`.
    event_loop.run(move |event, _, control_flow| {
        // Sin animaciones ni polling: el hilo duerme hasta que llega un evento.
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => app.on_resize(size),
            Event::UserEvent(event) => app.handle_user_event(event),
            _ => {}
        }

        // Cierre pedido desde el botón propio de la barra (mismo camino que CloseRequested).
        if app.close_requested {
            *control_flow = ControlFlow::Exit;
        }
    });
}

pub struct App {
    // --- WebViews primero: se destruyen antes que la ventana ---
    tabs: TabManager,
    toolbar: WebView,
    layer: Layer,
    window: Window,

    // --- Estado compartido ---
    pipeline: Arc<NetworkPipeline>,
    page_cache: Arc<PageCache>,
    proxy: EventLoopProxy<UserEvent>,

    // --- Contadores ---
    next_view_id: u64,

    // --- Estado de la ventana ---
    close_requested: bool,
    last_maximized: Cell<bool>,

    // --- Marcadores, opciones y overlay (panel/menú ocupan toda la ventana) ---
    bookmarks: Vec<Bookmark>,
    bookmarks_path: PathBuf,
    settings: Settings,
    settings_path: PathBuf,
    /// Altura lógica aplicada actualmente a la barra; cambia al mostrar/ocultar marcadores.
    toolbar_height: Cell<f64>,
    /// Revisión de la lista de marcadores: solo se envía la lista completa cuando cambia.
    bookmarks_rev: u64,
    sent_bookmarks_rev: Cell<u64>,
    overlay_open: bool,
    notice: String,
    notice_id: u64,
}

/// Snapshot serializable que Rust inyecta en la barra con `window.CatthoUI.render(...)`.
#[derive(Serialize)]
struct BrowserView {
    tabs: Vec<TabView>,
    active_id: Option<u64>,
    url: String,
    title: String,
    can_back: bool,
    can_forward: bool,
    loading: bool,
    maximized: bool,
    /// Solo se incluye cuando la lista cambió desde el último snapshot (ahorra IPC/RAM).
    #[serde(skip_serializing_if = "Option::is_none")]
    bookmarks: Option<Vec<Bookmark>>,
    bookmarks_bar_visible: bool,
    bookmarked_current: bool,
    can_bookmark: bool,
    show_bookmarks_bar: bool,
    keep_media_awake: bool,
    overlay_open: bool,
    notice: String,
    notice_id: u64,
}

impl App {
    /// Crea la primera pestaña (inevitablemente activa) y propaga cualquier error de arranque.
    fn open_initial_tab(&mut self) -> wry::Result<()> {
        let id = self.tabs.reserve_id();
        self.install_active_tab(id, HOME_URL, Some(HOME_TITLE.to_string()))?;
        self.refresh_ui();
        Ok(())
    }

    fn alloc_view_id(&mut self) -> ViewId {
        let id = ViewId(self.next_view_id);
        self.next_view_id += 1;
        id
    }

    // ---------------------------------------------------------------------
    // Construcción / destrucción de WebViews de contenido
    // ---------------------------------------------------------------------

    /// Construye la WebView de contenido y la instala como pestaña activa.
    ///
    /// El llamador debe haber dormido antes cualquier otra pestaña activa: este método no
    /// duerme nada por sí mismo, solo instala la nueva WebView (invariante de una sola activa).
    fn install_active_tab(
        &mut self,
        id: TabId,
        target: &str,
        title_override: Option<String>,
    ) -> wry::Result<()> {
        let view_id = self.alloc_view_id();
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        let bounds = content_bounds(size, scale, self.toolbar_height.get());

        let content = webview::build_content(
            &self.window,
            &self.layer,
            bounds,
            id,
            view_id,
            target,
            self.proxy.clone(),
            Arc::clone(&self.page_cache),
            Arc::clone(&self.pipeline),
        )?;

        // Si hay un panel/overlay abierto, el contenido nuevo nace oculto para no taparlo.
        if self.overlay_open {
            let _ = content.set_visible(false);
        }

        let display_url = normalize_display_url(target);
        let title = title_override.unwrap_or_else(|| fallback_title(&display_url));
        self.tabs
            .install_active(id, content, view_id, display_url, title);
        Ok(())
    }

    /// `true` si la pestaña está reproduciendo medios y el usuario permite conservarla viva.
    fn should_keep_awake(&self, id: TabId) -> bool {
        self.settings.keep_media_awake
            && self
                .tabs
                .get(id)
                .map(|tab| tab.media_playing)
                .unwrap_or(false)
    }

    /// Aparta la pestaña activa antes de activar otra:
    /// - con `force_sleep` (o sin medios) la duerme y libera su WebView;
    /// - si reproduce medios y la opción está activa, la deja viva pero oculta.
    ///
    /// `protect` es la pestaña que el usuario está a punto de recuperar: el límite de
    /// pestañas en segundo plano y la limpieza de inactivas nunca la eligen a ella.
    fn park_active(&mut self, force_sleep: bool, protect: Option<TabId>) {
        // Libera primero las pestañas en segundo plano que ya dejaron de reproducir
        // (por ejemplo, música pausada): así no conservan su WebView indefinidamente.
        self.tabs.sleep_idle_background_tabs_except(protect);

        let Some(active_id) = self.tabs.active_id() else {
            return;
        };
        if !force_sleep && self.should_keep_awake(active_id) {
            // Límite de pestañas con medios en segundo plano para no disparar la RAM.
            while self.tabs.background_count_except(protect) >= MAX_BACKGROUND_TABS {
                if self.tabs.sleep_oldest_background_except(protect).is_none() {
                    break;
                }
            }
            self.tabs.background_active();
            if let Some(tab) = self.tabs.get(active_id) {
                if let Some(webview) = tab.webview() {
                    if let Err(error) = webview.set_visible(false) {
                        eprintln!(
                            "Cattho: no se pudo ocultar la pestaña en segundo plano: {error}"
                        );
                    }
                    set_background_memory(webview);
                }
            }
            return;
        }
        self.tabs.sleep_active(); // <-- aquí se destruye la WebView y se libera RAM
    }

    /// Muestra una pestaña que ya estaba viva en segundo plano (medios reproduciéndose).
    fn wake_background_tab(&mut self, id: TabId) -> bool {
        if !self.tabs.activate_background(id) {
            return false;
        }
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        let bounds = content_bounds(size, scale, self.toolbar_height.get());
        if let Some(tab) = self.tabs.get(id) {
            if let Some(webview) = tab.webview() {
                set_active_memory(webview);
                if let Err(error) = webview.set_bounds(bounds) {
                    eprintln!("Cattho: no se pudo redimensionar la pestaña recuperada: {error}");
                }
                let _ = webview.set_visible(!self.overlay_open);
                if !self.overlay_open {
                    let _ = webview.focus();
                }
            }
        }
        true
    }

    /// Duerme/aparta la pestaña activa y despierta/crea `id` con `target`.
    ///
    /// Si construir la nueva WebView falla, intenta restaurar la pestaña anterior para no
    /// dejar la ventana sin contenido.
    fn switch_to(&mut self, id: TabId, target: &str, title_override: Option<String>) {
        let previous = self.tabs.active_id();

        // Si `id` es la misma pestaña activa (navegar a local/bloqueada), se destruye su
        // WebView antigua siempre. Si es otra pestaña, la anterior solo sobrevive oculta si
        // está reproduciendo medios.
        self.park_active(previous == Some(id), None);

        // Si `id` existía viva en segundo plano, se reemplaza por la nueva WebView.
        if let Some(tab) = self.tabs.get(id) {
            if tab.is_background() {
                self.tabs.sleep_tab(id);
            }
        }

        if let Err(error) = self.install_active_tab(id, target, title_override) {
            eprintln!("Cattho: no se pudo crear el WebView de contenido: {error}");
            if let Some(previous) = previous {
                let still_background = self
                    .tabs
                    .get(previous)
                    .map(|tab| tab.is_background())
                    .unwrap_or(false);
                if still_background {
                    // La pestaña anterior sigue viva (medios): basta con volver a mostrarla.
                    self.wake_background_tab(previous);
                } else {
                    self.restore_tab(previous);
                }
            }
        }
        self.refresh_ui();
    }

    /// Reintenta activar una pestaña que acababa de dormirse, tras un fallo de creación.
    fn restore_tab(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let url = tab.url().to_string();
        let title = tab.title().to_string();
        if let Err(error) = self.install_active_tab(id, &url, Some(title)) {
            eprintln!("Cattho: no se pudo restaurar la pestaña anterior: {error}");
        }
    }

    /// Crea una pestaña nueva en la página de inicio y la activa.
    fn new_home_tab(&mut self) {
        let id = self.tabs.reserve_id();
        self.switch_to(id, HOME_URL, Some(HOME_TITLE.to_string()));
    }

    fn bookmarks_bar_visible(&self) -> bool {
        self.settings.show_bookmarks_bar && !self.bookmarks.is_empty()
    }

    fn toolbar_height_logical(&self) -> f64 {
        toolbar_height_logical(self.bookmarks_bar_visible())
    }

    /// Aplica los límites actuales a la barra y a todas las WebViews vivas.
    ///
    /// Con el overlay abierto la barra ocupa toda la ventana y el contenido se oculta;
    /// las pestañas en segundo plano siguen ocultas pero conservan su WebView.
    fn apply_layout(&self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = self.window.scale_factor();

        if self.overlay_open {
            let full = Rect {
                position: PhysicalPosition::new(0i32, 0i32).into(),
                size: PhysicalSize::new(size.width, size.height).into(),
            };
            if let Err(error) = self.toolbar.set_bounds(full) {
                eprintln!("Cattho: no se pudo expandir la barra para el panel: {error}");
            }
            for tab in self.tabs.tabs() {
                if let Some(webview) = tab.webview() {
                    let _ = webview.set_visible(false);
                }
            }
            return;
        }

        let logical_height = self.toolbar_height.get();
        let toolbar_rect = toolbar_bounds(size, scale, logical_height);
        let content_rect = content_bounds(size, scale, logical_height);

        if let Err(error) = self.toolbar.set_bounds(toolbar_rect) {
            eprintln!("Cattho: no se pudo redimensionar la barra: {error}");
        }
        for tab in self.tabs.tabs() {
            if let Some(webview) = tab.webview() {
                if let Err(error) = webview.set_bounds(content_rect) {
                    eprintln!("Cattho: no se pudo redimensionar el contenido: {error}");
                }
                if let Err(error) = webview.set_visible(tab.is_active()) {
                    eprintln!("Cattho: no se pudo cambiar la visibilidad de la pestaña: {error}");
                }
            }
        }
    }

    /// Lee el estado actual y lo envía a la barra como JSON.
    fn refresh_ui(&self) {
        self.last_maximized.set(self.window.is_maximized());

        // La barra de marcadores cambia la altura de la barra: se recalcula el layout antes
        // de enviar el snapshot para que el DOM y las WebViews tengan las mismas medidas.
        let desired_height = self.toolbar_height_logical();
        if (desired_height - self.toolbar_height.get()).abs() > 0.01 {
            self.toolbar_height.set(desired_height);
            self.apply_layout();
        }

        let view = self.snapshot();
        let Ok(json) = serde_json::to_string(&view) else {
            return;
        };
        // `window.CatthoUI` puede no existir aún durante el arranque; el `&&` lo hace inocuo.
        let script = format!("window.CatthoUI && window.CatthoUI.render({json});");
        let _ = self.toolbar.evaluate_script(&script);
    }

    fn snapshot(&self) -> BrowserView {
        let active = self.tabs.active();
        let webview = self.tabs.active_webview();
        let active_url = active.map(|tab| tab.url().to_string()).unwrap_or_default();
        let current_bookmark_url = bookmarkable_url(&active_url);
        let can_bookmark = current_bookmark_url.is_some();
        let bookmarked_current = current_bookmark_url
            .as_ref()
            .map(|url| self.bookmarks.iter().any(|bookmark| &bookmark.url == url))
            .unwrap_or(false);

        let send_bookmarks = self.sent_bookmarks_rev.get() != self.bookmarks_rev;
        if send_bookmarks {
            self.sent_bookmarks_rev.set(self.bookmarks_rev);
        }

        BrowserView {
            tabs: self
                .tabs
                .tabs()
                .iter()
                .map(|tab| TabView {
                    id: tab.id.0,
                    title: tab.title().to_string(),
                    url: tab.url().to_string(),
                    active: tab.is_active(),
                    sleeping: tab.is_sleeping(),
                    loading: tab.loading,
                    media: tab.media_playing,
                })
                .collect(),
            active_id: self.tabs.active_id().map(|id| id.0),
            url: active_url,
            title: active
                .map(|tab| tab.title().to_string())
                .unwrap_or_default(),
            can_back: webview
                .and_then(|webview| webview.can_go_back().ok())
                .unwrap_or(false),
            can_forward: webview
                .and_then(|webview| webview.can_go_forward().ok())
                .unwrap_or(false),
            loading: active.map(|tab| tab.loading).unwrap_or(false),
            maximized: self.window.is_maximized(),
            bookmarks: if send_bookmarks {
                Some(self.bookmarks.clone())
            } else {
                None
            },
            bookmarks_bar_visible: self.bookmarks_bar_visible(),
            bookmarked_current,
            can_bookmark,
            show_bookmarks_bar: self.settings.show_bookmarks_bar,
            keep_media_awake: self.settings.keep_media_awake,
            overlay_open: self.overlay_open,
            notice: self.notice.clone(),
            notice_id: self.notice_id,
        }
    }

    // ---------------------------------------------------------------------
    // Acciones del usuario
    // ---------------------------------------------------------------------

    fn activate_tab(&mut self, id: TabId) {
        if self.tabs.active_id() == Some(id) {
            return;
        }
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let is_background = tab.is_background();
        // Puede estar dormida o sin WebView (tras un fallo); siempre guarda URL y título.
        let url = tab.url().to_string();
        let title = tab.title().to_string();

        if is_background {
            // Pestaña que seguía viva porque reproducía medios: solo hay que mostrarla.
            // Se protege del límite de fondos para no dormir justo la que se quiere ver.
            self.park_active(false, Some(id));
            if self.wake_background_tab(id) {
                self.refresh_ui();
                return;
            }
        }
        self.switch_to(id, &url, Some(title));
    }

    fn close_tab(&mut self, id: TabId) {
        if self.tabs.get(id).is_none() {
            return;
        }
        match self.tabs.remove(id) {
            Some(CloseResult::Background) => self.refresh_ui(),
            Some(CloseResult::Active { next }) => {
                if let Some(next_id) = next {
                    // `remove` ya durmió/destruyó la activa; activar la vecina la despierta.
                    self.activate_tab(next_id);
                } else {
                    // Siempre debe quedar al menos una pestaña: nueva pestaña de inicio.
                    self.new_home_tab();
                }
            }
            None => {}
        }
    }

    /// Procesa lo escrito en la barra de direcciones.
    fn navigate_active(&mut self, raw: &str) {
        let url = match resolve_input(raw) {
            Ok(url) => url,
            Err(InputError::Empty) => {
                self.refresh_ui();
                return;
            }
            Err(InputError::Invalid) => {
                let reason = BlockReason::InvalidUrl.message();
                self.show_blocked(raw, &reason);
                return;
            }
        };

        match self.pipeline.evaluate(url.as_str()) {
            // Remota: se carga en la MISMA WebView para conservar el historial (Atrás/Adelante).
            Verdict::AllowNetwork { url } => self.load_remote_in_active(url),
            // Local canónica (home o blocked ya construida): se reconstruye con `with_url`
            // para que en Windows wry aplique el workaround del protocolo custom.
            Verdict::ServeLocal { url } => {
                let id = match self.tabs.active_id() {
                    Some(id) => id,
                    None => self.tabs.reserve_id(),
                };
                self.switch_to(id, url.as_str(), None);
            }
            // Bloqueada: se muestra la página local de bloqueo en esta pestaña.
            Verdict::Blocked {
                attempted_url,
                reason,
            } => self.show_blocked(&attempted_url, &reason.message()),
        }
    }

    /// Navega a una URL remota ya autorizada reutilizando la WebView activa (conserva historial).
    /// Si no hay WebView activa o `load_url` falla, reconstruye como respaldo.
    fn load_remote_in_active(&mut self, url: Url) {
        let target = url.to_string();
        let fallback = fallback_title(&target);

        let mut loaded_in_place = false;
        if let Some(webview) = self.tabs.active_webview() {
            match webview.load_url(&target) {
                Ok(()) => loaded_in_place = true,
                Err(error) => {
                    eprintln!("Cattho: load_url falló, se reconstruirá la WebView: {error}");
                }
            }
        }

        if loaded_in_place {
            if let Some(tab) = self.tabs.active_mut() {
                tab.set_url(target);
                tab.set_title(fallback);
                tab.loading = true;
            }
            self.refresh_ui();
            return;
        }

        let id = match self.tabs.active_id() {
            Some(id) => id,
            None => self.tabs.reserve_id(),
        };
        self.switch_to(id, &target, Some(fallback));
    }

    /// Reemplaza el contenido de la pestaña activa por la página local de bloqueo.
    fn show_blocked(&mut self, attempted_url: &str, reason: &str) {
        let page = LocalPage::blocked(attempted_url, reason);
        let target = page.to_url().to_string();
        let id = match self.tabs.active_id() {
            Some(id) => id,
            None => self.tabs.reserve_id(),
        };
        self.switch_to(id, &target, None);
    }

    /// Abre en una pestaña nueva una URL solicitada por la página (`target="_blank"`,
    /// `window.open`). Vuelve a pasar por la cadena de red: una ventana emergente hacia un
    /// tracker también termina en la página de bloqueo.
    fn open_new_tab_from_page(&mut self, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() || raw == "about:blank" {
            return;
        }

        let target = match self.pipeline.evaluate(raw) {
            Verdict::AllowNetwork { url } | Verdict::ServeLocal { url } => url.to_string(),
            Verdict::Blocked {
                attempted_url,
                reason,
            } => LocalPage::blocked(attempted_url, reason.message())
                .to_url()
                .to_string(),
        };

        let id = self.tabs.reserve_id();
        self.switch_to(id, &target, None);
    }

    fn go_back(&mut self) {
        if let Some(webview) = self.tabs.active_webview() {
            if webview.can_go_back().unwrap_or(false) {
                if let Err(error) = webview.go_back() {
                    eprintln!("Cattho: no se pudo ir atrás: {error}");
                }
            }
        }
        self.refresh_ui();
    }

    fn go_forward(&mut self) {
        if let Some(webview) = self.tabs.active_webview() {
            if webview.can_go_forward().unwrap_or(false) {
                if let Err(error) = webview.go_forward() {
                    eprintln!("Cattho: no se pudo ir adelante: {error}");
                }
            }
        }
        self.refresh_ui();
    }

    fn reload_active(&mut self) {
        let mut reloaded = false;
        if let Some(webview) = self.tabs.active_webview() {
            match webview.reload() {
                Ok(()) => reloaded = true,
                Err(error) => eprintln!("Cattho: no se pudo recargar: {error}"),
            }
        }
        if reloaded {
            if let Some(tab) = self.tabs.active_mut() {
                tab.loading = true;
            }
        }
        self.refresh_ui();
    }

    // ---------------------------------------------------------------------
    // Marcadores, opciones y overlay
    // ---------------------------------------------------------------------

    fn save_bookmarks(&mut self) {
        if let Err(error) = bookmarks::save(&self.bookmarks_path, &self.bookmarks) {
            eprintln!("Cattho: no se pudieron guardar los marcadores: {error}");
            self.set_notice("No se pudieron guardar los marcadores.");
        }
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.settings_path) {
            eprintln!("Cattho: no se pudieron guardar las preferencias: {error}");
        }
    }

    fn set_notice(&mut self, message: impl Into<String>) {
        self.notice = message.into();
        self.notice_id = self.notice_id.wrapping_add(1).max(1);
    }

    /// Añade o quita de marcadores la página activa (solo http/https).
    fn toggle_bookmark(&mut self) {
        let Some((url, title)) = self
            .tabs
            .active()
            .and_then(|tab| bookmarkable_url(tab.url()).map(|url| (url, tab.title().to_string())))
        else {
            return;
        };

        if let Some(index) = self
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.url == url)
        {
            self.bookmarks.remove(index);
            self.save_bookmarks();
            self.bookmarks_rev += 1;
            self.set_notice("Marcador eliminado.");
        } else {
            let Some(bookmark) = Bookmark::new(&title, &url) else {
                return;
            };
            if bookmarks::add_unique(&mut self.bookmarks, bookmark) {
                self.save_bookmarks();
                self.bookmarks_rev += 1;
                self.set_notice("Marcador añadido.");
            } else {
                self.set_notice("No se pudo añadir el marcador (límite alcanzado).");
            }
        }
        self.refresh_ui();
    }

    fn remove_bookmark(&mut self, url: &str) {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|bookmark| bookmark.url != url);
        if self.bookmarks.len() != before {
            self.save_bookmarks();
            self.bookmarks_rev += 1;
            self.set_notice("Marcador eliminado.");
            self.refresh_ui();
        }
    }

    /// Abre un marcador en la pestaña activa (misma cadena de red que una URL escrita).
    fn open_bookmark(&mut self, raw: &str) {
        let Ok(parsed) = Url::parse(raw) else {
            return;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return;
        }
        // Si el panel estaba abierto (gestor de marcadores), se cierra antes de navegar.
        if self.overlay_open {
            self.overlay_open = false;
            self.apply_layout();
        }
        match self.pipeline.evaluate(parsed.as_str()) {
            Verdict::AllowNetwork { url } => self.load_remote_in_active(url),
            Verdict::ServeLocal { url } => {
                let id = self
                    .tabs
                    .active_id()
                    .unwrap_or_else(|| self.tabs.reserve_id());
                self.switch_to(id, url.as_str(), None);
            }
            Verdict::Blocked {
                attempted_url,
                reason,
            } => self.show_blocked(&attempted_url, &reason.message()),
        }
    }

    fn import_bookmarks(&mut self, html: &str) {
        if html.len() > bookmarks::MAX_IMPORT_BYTES {
            self.set_notice("El archivo supera el máximo de 8 MB.");
            self.refresh_ui();
            return;
        }
        let summary = bookmarks::import_html(&mut self.bookmarks, html);
        if summary.added > 0 {
            self.save_bookmarks();
            self.bookmarks_rev += 1;
        }
        let message = import_notice(summary);
        self.set_notice(message);
        self.refresh_ui();
    }

    fn set_show_bookmarks_bar(&mut self, value: bool) {
        if self.settings.show_bookmarks_bar == value {
            return;
        }
        self.settings.show_bookmarks_bar = value;
        self.save_settings();
        self.refresh_ui(); // recalcula la altura de la barra y el layout
    }

    fn set_keep_media_awake(&mut self, value: bool) {
        if self.settings.keep_media_awake == value {
            return;
        }
        self.settings.keep_media_awake = value;
        self.save_settings();
        if !value {
            // Al desactivar la opción se liberan las WebViews ocultas que reproducían.
            let freed = self.tabs.sleep_background_tabs();
            if freed == 1 {
                self.set_notice("Se liberó 1 pestaña en segundo plano.");
            } else if freed > 1 {
                self.set_notice(format!("Se liberaron {freed} pestañas en segundo plano."));
            }
        }
        self.refresh_ui();
    }

    /// Abre/cierra el panel u overlay: la barra ocupa toda la ventana y el contenido se oculta.
    fn set_overlay(&mut self, open: bool) {
        if self.overlay_open == open {
            return;
        }
        self.overlay_open = open;
        self.apply_layout();
        // El foco acompaña al panel (para Escape y teclado) y vuelve al contenido al cerrar.
        if open {
            let _ = self.toolbar.focus();
        } else if let Some(webview) = self.tabs.active_webview() {
            let _ = webview.focus();
        }
        self.refresh_ui();
    }

    // ---------------------------------------------------------------------
    // Eventos
    // ---------------------------------------------------------------------

    fn handle_ui_message(&mut self, payload: &str) {
        match serde_json::from_str::<UiCommand>(payload) {
            Ok(command) => self.handle_ui_command(command),
            Err(error) => eprintln!("Cattho: comando IPC inválido: {error}"),
        }
    }

    fn handle_ui_command(&mut self, command: UiCommand) {
        match command {
            UiCommand::Ready => self.refresh_ui(),
            UiCommand::Navigate { url } => self.navigate_active(&url),
            UiCommand::NewTab => self.new_home_tab(),
            UiCommand::CloseTab { id } => self.close_tab(TabId(id)),
            UiCommand::SelectTab { id } => self.activate_tab(TabId(id)),
            UiCommand::Back => self.go_back(),
            UiCommand::Forward => self.go_forward(),
            UiCommand::Reload => self.reload_active(),
            UiCommand::ToggleBookmark => self.toggle_bookmark(),
            UiCommand::RemoveBookmark { url } => self.remove_bookmark(&url),
            UiCommand::OpenBookmark { url } => self.open_bookmark(&url),
            UiCommand::ImportBookmarks { html } => self.import_bookmarks(&html),
            UiCommand::SetShowBookmarksBar { value } => self.set_show_bookmarks_bar(value),
            UiCommand::SetKeepMediaAwake { value } => self.set_keep_media_awake(value),
            UiCommand::SetOverlay { open } => self.set_overlay(open),
            UiCommand::Minimize => self.window.set_minimized(true),
            UiCommand::ToggleMaximize => self.toggle_maximize(),
            UiCommand::CloseWindow => self.close_requested = true,
            UiCommand::DragWindow => {
                if let Err(error) = self.window.drag_window() {
                    eprintln!("Cattho: no se pudo arrastrar la ventana: {error}");
                }
            }
        }
    }

    /// Alterna entre maximizada y restaurada; el icono de la barra se actualiza al volver.
    fn toggle_maximize(&mut self) {
        let maximized = self.window.is_maximized();
        self.window.set_maximized(!maximized);
        self.refresh_ui();
    }

    fn handle_user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::UiMessage(payload) => self.handle_ui_message(&payload),

            UserEvent::PageTitle {
                tab_id,
                view_id,
                title,
            } => {
                if !self.is_live_view(tab_id, view_id) {
                    return;
                }
                let title = clamp_title(&title, MAX_TITLE_CHARS);
                if title.is_empty() {
                    return;
                }
                if let Some(tab) = self.tabs.get_mut(tab_id) {
                    tab.set_title(title);
                }
                self.refresh_ui();
            }

            UserEvent::PageLoad {
                tab_id,
                view_id,
                phase,
                url,
            } => self.handle_page_load(tab_id, view_id, phase, &url),

            UserEvent::NewWindow {
                tab_id,
                view_id,
                url,
            } => {
                if self.is_current_view(tab_id, view_id) {
                    self.open_new_tab_from_page(&url);
                }
            }

            UserEvent::Blocked {
                tab_id,
                view_id,
                attempted_url,
                reason,
            } => {
                if self.is_current_view(tab_id, view_id) {
                    self.show_blocked(&attempted_url, &reason);
                }
            }

            UserEvent::MediaState {
                tab_id,
                view_id,
                playing,
            } => self.handle_media_state(tab_id, view_id, playing),
        }
    }

    /// Un evento solo es válido si viene de la WebView de la pestaña activa actual.
    /// Cualquier callback tardío de una WebView destruida se descarta aquí.
    fn is_current_view(&self, tab_id: TabId, view_id: ViewId) -> bool {
        self.tabs.active_id() == Some(tab_id)
            && self.tabs.get(tab_id).and_then(|tab| tab.view_id()) == Some(view_id)
    }

    /// Como `is_current_view`, pero también acepta pestañas vivas en segundo plano.
    fn is_live_view(&self, tab_id: TabId, view_id: ViewId) -> bool {
        self.tabs.get(tab_id).and_then(|tab| tab.view_id()) == Some(view_id)
    }

    /// Actualiza si una pestaña viva reproduce medios. Acepta también pestañas en
    /// segundo plano: si dejan de reproducir se dormirán en el próximo cambio de pestaña.
    fn handle_media_state(&mut self, tab_id: TabId, view_id: ViewId, playing: bool) {
        if !self.is_live_view(tab_id, view_id) {
            return;
        }
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        if tab.media_playing == playing {
            return;
        }
        tab.media_playing = playing;
        self.refresh_ui();
    }

    fn handle_page_load(&mut self, tab_id: TabId, view_id: ViewId, phase: LoadPhase, url: &str) {
        if !self.is_live_view(tab_id, view_id) {
            return;
        }

        // En Windows las páginas locales llegan como `http://cattho.home/`; se normaliza
        // solo para mostrar. El pipeline nunca ve esta forma normalizada.
        let normalized = normalize_display_url(url);
        if normalized.is_empty() || normalized == "about:blank" {
            return;
        }
        let fallback = fallback_title(&normalized);

        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.set_url(normalized);
            match phase {
                LoadPhase::Started => {
                    tab.loading = true;
                    // Título provisional hasta que la página notifique el suyo.
                    tab.set_title(fallback);
                }
                LoadPhase::Finished => {
                    tab.loading = false;
                    if tab.title().trim().is_empty() {
                        tab.set_title(fallback);
                    }
                }
            }
        }
        self.refresh_ui();
    }

    // ---------------------------------------------------------------------
    // Redimensionado
    // ---------------------------------------------------------------------

    fn on_resize(&mut self, size: PhysicalSize<u32>) {
        // El estado maximizado también cambia desde el SO (Win+↑/↓, snap, barra de tareas).
        // `WM_SIZE` actualiza el flag antes de emitir `Resized`, así que aquí ya es el nuevo.
        if self.window.is_maximized() != self.last_maximized.get() {
            self.refresh_ui();
        }
        // Al minimizar, algunos backends reportan 0x0: no tiene sentido redimensionar a eso.
        if size.width == 0 || size.height == 0 {
            return;
        }
        // `apply_layout` tiene en cuenta la barra de marcadores, el overlay abierto y
        // las pestañas vivas en segundo plano (que deben seguir ocultas).
        self.apply_layout();
    }
}

// -------------------------------------------------------------------------
// Iconos de la aplicación
// -------------------------------------------------------------------------

// RGBA crudo generado por `scripts/logo/build_assets.mjs` (sin decoder PNG en Rust).
// En Linux se usa 256×256 para que el gestor de ventanas lo escale; en Windows, 64×64
// para la barra de título y 256×256 para la barra de tareas / Alt+Tab.
#[cfg(target_os = "linux")]
const WINDOW_ICON: (&[u8], u32) = (include_bytes!("../assets/logo/cattho-icon-256.rgba"), 256);
#[cfg(not(target_os = "linux"))]
const WINDOW_ICON: (&[u8], u32) = (include_bytes!("../assets/logo/cattho-icon-64.rgba"), 64);

#[cfg(target_os = "windows")]
const TASKBAR_ICON: (&[u8], u32) = (include_bytes!("../assets/logo/cattho-icon-256.rgba"), 256);

fn rgba_icon((rgba, size): (&[u8], u32)) -> Option<Icon> {
    match Icon::from_rgba(rgba.to_vec(), size, size) {
        Ok(icon) => Some(icon),
        Err(error) => {
            eprintln!("Cattho: no se pudo crear el icono {size}x{size}: {error:?}");
            None
        }
    }
}

fn window_icon() -> Option<Icon> {
    rgba_icon(WINDOW_ICON)
}

#[cfg(target_os = "windows")]
fn taskbar_icon() -> Option<Icon> {
    rgba_icon(TASKBAR_ICON)
}

// -------------------------------------------------------------------------
// Utilidades de layout y texto
// -------------------------------------------------------------------------

/// Altura lógica total de la barra según si la barra de marcadores está visible.
pub fn toolbar_height_logical(bookmarks_bar_visible: bool) -> f64 {
    if bookmarks_bar_visible {
        TOOLBAR_BASE_HEIGHT_LOGICAL + BOOKMARKS_BAR_HEIGHT_LOGICAL
    } else {
        TOOLBAR_BASE_HEIGHT_LOGICAL
    }
}

/// Altura física de la barra: 78 o 106 px lógicos escalados por el DPI, sin superar la ventana.
fn toolbar_height_px(size: PhysicalSize<u32>, scale: f64, logical_height: f64) -> u32 {
    let desired = (logical_height * scale).round().max(1.0) as u32;
    desired.min(size.height)
}

fn toolbar_bounds(size: PhysicalSize<u32>, scale: f64, logical_height: f64) -> Rect {
    Rect {
        position: PhysicalPosition::new(0i32, 0i32).into(),
        size: PhysicalSize::new(size.width, toolbar_height_px(size, scale, logical_height)).into(),
    }
}

fn content_bounds(size: PhysicalSize<u32>, scale: f64, logical_height: f64) -> Rect {
    let top = toolbar_height_px(size, scale, logical_height);
    Rect {
        position: PhysicalPosition::new(0i32, top as i32).into(),
        size: PhysicalSize::new(size.width, size.height.saturating_sub(top)).into(),
    }
}

/// Devuelve la URL canónica si la página activa se puede marcar (solo http/https).
fn bookmarkable_url(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    Some(parsed.to_string())
}

/// Concuerda un número con su sustantivo: `1 duplicado` / `2 duplicados`.
fn count_label(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// Mensaje en español con el resultado de una importación de marcadores.
fn import_notice(summary: ImportSummary) -> String {
    if summary.added == 0 && summary.skipped() == 0 {
        return "No se encontraron marcadores en el archivo.".to_string();
    }
    let mut message = if summary.added == 1 {
        "Importado 1 marcador.".to_string()
    } else {
        format!("Importados {} marcadores.", summary.added)
    };
    let mut details = Vec::new();
    if summary.duplicates > 0 {
        details.push(count_label(summary.duplicates, "duplicado", "duplicados"));
    }
    if summary.invalid > 0 {
        details.push(count_label(summary.invalid, "no válido", "no válidos"));
    }
    if summary.limited > 0 {
        details.push(count_label(
            summary.limited,
            "descartado por límite",
            "descartados por límite",
        ));
    }
    if !details.is_empty() {
        message.push_str(&format!(" Omitidos: {}.", details.join(", ")));
    }
    message
}

/// En Windows, pide a WebView2 que reduzca memoria mientras la pestaña está oculta.
/// En otros sistemas no hay API equivalente en `wry` y no hace nada.
fn set_background_memory(webview: &WebView) {
    #[cfg(target_os = "windows")]
    {
        use wry::{MemoryUsageLevel, WebViewExtWindows};
        let _ = webview.set_memory_usage_level(MemoryUsageLevel::Low);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = webview;
    }
}

/// Restaura el nivel de memoria normal al volver a mostrar una pestaña (Windows).
fn set_active_memory(webview: &WebView) {
    #[cfg(target_os = "windows")]
    {
        use wry::{MemoryUsageLevel, WebViewExtWindows};
        let _ = webview.set_memory_usage_level(MemoryUsageLevel::Normal);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = webview;
    }
}

/// Título provisional razonable para una URL, antes de que la página notifique el suyo.
fn fallback_title(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return clamp_title(url, MAX_TITLE_CHARS);
    };
    if let Some(page) = LocalPage::from_url(&parsed) {
        return match page {
            LocalPage::Home => HOME_TITLE.to_string(),
            LocalPage::Blocked { .. } => BLOCKED_TITLE.to_string(),
        };
    }
    match parsed.scheme() {
        "http" | "https" => {
            let host = parsed.host_str().unwrap_or(url);
            host.strip_prefix("www.").unwrap_or(host).to_string()
        }
        _ => clamp_title(url, MAX_TITLE_CHARS),
    }
}

/// Recorta un título de página (texto no confiable) a un máximo de caracteres.
fn clamp_title(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::ImportSummary;

    #[test]
    fn altura_de_barra_suma_la_barra_de_marcadores() {
        assert_eq!(toolbar_height_logical(false), 78.0);
        assert_eq!(toolbar_height_logical(true), 106.0);
    }

    fn rect_fisico(rect: Rect, scale: f64) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
        (
            rect.position.to_physical(scale),
            rect.size.to_physical(scale),
        )
    }

    #[test]
    fn limites_de_barra_y_contenido_respetan_dpi_y_marcadores() {
        let size = PhysicalSize::new(1000u32, 800u32);
        let (_, toolbar_size) = rect_fisico(toolbar_bounds(size, 1.0, 78.0), 1.0);
        let (content_pos, content_size) = rect_fisico(content_bounds(size, 1.0, 78.0), 1.0);
        assert_eq!(toolbar_size.height, 78);
        assert_eq!(content_pos.y, 78);
        assert_eq!(content_size.height, 722);

        // Con barra de marcadores (106) y escala 2x: 212 px físicos.
        let (_, toolbar_size) = rect_fisico(toolbar_bounds(size, 2.0, 106.0), 2.0);
        let (content_pos, content_size) = rect_fisico(content_bounds(size, 2.0, 106.0), 2.0);
        assert_eq!(toolbar_size.height, 212);
        assert_eq!(content_pos.y, 212);
        assert_eq!(content_size.height, 588);

        // Si la ventana es más baja que la barra, nunca se desborda.
        let tiny = PhysicalSize::new(300u32, 60u32);
        let (_, toolbar_size) = rect_fisico(toolbar_bounds(tiny, 1.0, 106.0), 1.0);
        let (_, content_size) = rect_fisico(content_bounds(tiny, 1.0, 106.0), 1.0);
        assert_eq!(toolbar_size.height, 60);
        assert_eq!(content_size.height, 0);
    }

    #[test]
    fn solo_http_y_https_se_pueden_marcar() {
        assert_eq!(
            bookmarkable_url("https://example.com").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            bookmarkable_url("http://example.com/a").as_deref(),
            Some("http://example.com/a")
        );
        assert_eq!(bookmarkable_url("cattho://home"), None);
        assert_eq!(bookmarkable_url("javascript:alert(1)"), None);
        assert_eq!(bookmarkable_url(""), None);
    }

    #[test]
    fn aviso_de_importacion_resume_y_concuerda() {
        assert_eq!(
            import_notice(ImportSummary::default()),
            "No se encontraron marcadores en el archivo."
        );
        assert_eq!(
            import_notice(ImportSummary {
                added: 1,
                duplicates: 0,
                invalid: 0,
                limited: 0,
            }),
            "Importado 1 marcador."
        );
        assert_eq!(
            import_notice(ImportSummary {
                added: 3,
                duplicates: 2,
                invalid: 1,
                limited: 0,
            }),
            "Importados 3 marcadores. Omitidos: 2 duplicados, 1 no válido."
        );
        assert_eq!(
            import_notice(ImportSummary {
                added: 0,
                duplicates: 0,
                invalid: 0,
                limited: 5,
            }),
            "Importados 0 marcadores. Omitidos: 5 descartados por límite."
        );
    }
}
