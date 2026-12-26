//! `App`: orquesta ventana, barra, pestañas, cadena de red y eventos.
//!
//! Toda la mutación de estado ocurre en el hilo principal, dentro del callback del event loop
//! de `tao`. Los callbacks de las WebViews solo envían `UserEvent`; la barra solo envía
//! `UiCommand` por IPC. Así no hay locks alrededor de `App` ni carreras entre pestañas.

use std::cell::Cell;
use std::sync::Arc;

use serde::Serialize;
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Window, WindowBuilder};
use url::Url;
use wry::{Rect, WebView};

use crate::events::{LoadPhase, UiCommand, UserEvent, ViewId};
use crate::network::blocker::default_blocklist;
use crate::network::input::{resolve_input, InputError};
use crate::network::{BlockReason, NetworkPipeline, Verdict};
use crate::pages::{LocalPage, PageCache};
use crate::platform::{self, Layer};
use crate::protocol::normalize_display_url;
use crate::tabs::{CloseResult, TabId, TabManager, TabView};
use crate::webview;

/// Altura lógica de la barra superior: 34 px (pestañas) + 42 px (navegación) + 2 px (carga).
/// El CSS de `ui/` usa exactamente estas medidas.
pub const TOOLBAR_HEIGHT_LOGICAL: f64 = 78.0;

const HOME_URL: &str = "cattho://home";
const HOME_TITLE: &str = "Nueva pestaña";
const BLOCKED_TITLE: &str = "Navegación bloqueada";
const MAX_TITLE_CHARS: usize = 160;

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

    // La barra se crea una sola vez y vive hasta cerrar la aplicación.
    let size = window.inner_size();
    let scale = window.scale_factor();
    let toolbar = webview::build_toolbar(&window, &layer, toolbar_bounds(size, scale), proxy.clone())?;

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
    };

    // Pestaña inicial: `cattho://home`.
    app.open_initial_tab()?;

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
        let bounds = content_bounds(size, scale);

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

        let display_url = normalize_display_url(target);
        let title = title_override.unwrap_or_else(|| fallback_title(&display_url));
        self.tabs
            .install_active(id, content, view_id, display_url, title);
        Ok(())
    }

    /// Duerme la pestaña activa y despierta/crea `id` con `target`.
    ///
    /// Si construir la nueva WebView falla, intenta restaurar la pestaña anterior para no
    /// dejar la ventana sin contenido.
    fn switch_to(&mut self, id: TabId, target: &str, title_override: Option<String>) {
        // Si `id` es la misma pestaña activa (navegar a local/bloqueada), también se duerme
        // primero: `sleep_active` guarda su URL/título actuales y destruye la WebView antigua.
        // Así, si construir la nueva falla, `restore_tab(previous)` puede recuperar la anterior.
        let previous = self.tabs.active_id();
        self.tabs.sleep_active(); // <-- aquí se destruye la WebView anterior y se libera RAM

        if let Err(error) = self.install_active_tab(id, target, title_override) {
            eprintln!("Cattho: no se pudo crear el WebView de contenido: {error}");
            if let Some(previous) = previous {
                self.restore_tab(previous);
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

    /// Lee el estado actual y lo envía a la barra como JSON.
    fn refresh_ui(&self) {
        self.last_maximized.set(self.window.is_maximized());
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
                })
                .collect(),
            active_id: self.tabs.active_id().map(|id| id.0),
            url: active.map(|tab| tab.url().to_string()).unwrap_or_default(),
            title: active.map(|tab| tab.title().to_string()).unwrap_or_default(),
            can_back: webview
                .and_then(|webview| webview.can_go_back().ok())
                .unwrap_or(false),
            can_forward: webview
                .and_then(|webview| webview.can_go_forward().ok())
                .unwrap_or(false),
            loading: active.map(|tab| tab.loading).unwrap_or(false),
            maximized: self.window.is_maximized(),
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
        // Puede estar dormida o sin WebView (tras un fallo); siempre guarda URL y título.
        let url = tab.url().to_string();
        let title = tab.title().to_string();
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
                if !self.is_current_view(tab_id, view_id) {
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
        }
    }

    /// Un evento solo es válido si viene de la WebView de la pestaña activa actual.
    /// Cualquier callback tardío de una WebView destruida se descarta aquí.
    fn is_current_view(&self, tab_id: TabId, view_id: ViewId) -> bool {
        self.tabs.active_id() == Some(tab_id)
            && self.tabs.get(tab_id).and_then(|tab| tab.view_id()) == Some(view_id)
    }

    fn handle_page_load(&mut self, tab_id: TabId, view_id: ViewId, phase: LoadPhase, url: &str) {
        if !self.is_current_view(tab_id, view_id) {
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
        let scale = self.window.scale_factor();
        let toolbar_rect = toolbar_bounds(size, scale);
        let content_rect = content_bounds(size, scale);

        if let Err(error) = self.toolbar.set_bounds(toolbar_rect) {
            eprintln!("Cattho: no se pudo redimensionar la barra: {error}");
        }
        if let Some(webview) = self.tabs.active_webview() {
            if let Err(error) = webview.set_bounds(content_rect) {
                eprintln!("Cattho: no se pudo redimensionar el contenido: {error}");
            }
        }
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

/// Altura física de la barra: 78 px lógicos escalados por el DPI, sin superar la ventana.
fn toolbar_height_px(size: PhysicalSize<u32>, scale: f64) -> u32 {
    let desired = (TOOLBAR_HEIGHT_LOGICAL * scale).round().max(1.0) as u32;
    desired.min(size.height)
}

fn toolbar_bounds(size: PhysicalSize<u32>, scale: f64) -> Rect {
    Rect {
        position: PhysicalPosition::new(0i32, 0i32).into(),
        size: PhysicalSize::new(size.width, toolbar_height_px(size, scale)).into(),
    }
}

fn content_bounds(size: PhysicalSize<u32>, scale: f64) -> Rect {
    let top = toolbar_height_px(size, scale);
    Rect {
        position: PhysicalPosition::new(0i32, top as i32).into(),
        size: PhysicalSize::new(size.width, size.height.saturating_sub(top)).into(),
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
