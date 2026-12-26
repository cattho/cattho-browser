//! Pequeña capa de plataforma para incrustar varias WebViews en la misma ventana.
//!
//! - Windows/macOS: `wry` usa `build_as_child(&window)`, que crea la WebView como hija
//!   del HWND/NSView de la ventana.
//! - Linux: `build_as_child` solo funciona en X11. Para soportar X11 y Wayland usamos
//!   `build_gtk(&gtk::Fixed)`, el mismo patrón que el ejemplo `gtk_multiwebview` de wry.
//!
//! `tao` ya bombea el bucle de GTK en su event loop en Linux, así que no hace falta
//! llamar a `gtk::main_iteration_do` desde aquí.

use tao::window::Window;
use wry::{WebView, WebViewBuilder};

/// Contenedor donde se incrustan las WebViews hijas.
#[cfg(target_os = "linux")]
pub type Layer = gtk::Fixed;

/// En Windows/macOS no se necesita contenedor extra: un tipo vacío mantiene la misma firma.
#[cfg(not(target_os = "linux"))]
pub struct Layer;

/// Prepara el contenedor de WebViews hijas.
#[cfg(target_os = "linux")]
pub fn create_layer(window: &Window) -> Layer {
    use gtk::prelude::*;
    use tao::platform::unix::WindowExtUnix;

    let fixed = gtk::Fixed::new();
    // `tao` crea esta caja vertical para toda ventana en Linux; si no existe, el backend
    // de tao cambió y conviene fallar ruidosamente al arrancar en vez de mostrar una ventana vacía.
    let vbox = window
        .default_vbox()
        .expect("tao debe exponer default_vbox() en Linux");
    vbox.pack_start(&fixed, true, true, 0);
    fixed.show_all();
    fixed
}

/// En Windows/macOS no hay contenedor extra.
#[cfg(not(target_os = "linux"))]
pub fn create_layer(_window: &Window) -> Layer {
    Layer
}

/// Construye una WebView hija dentro de la ventana (y del contenedor Linux si aplica).
pub fn build_webview(
    builder: WebViewBuilder<'_>,
    window: &Window,
    layer: &Layer,
) -> wry::Result<WebView> {
    #[cfg(target_os = "linux")]
    {
        use wry::WebViewBuilderExtUnix;
        let _ = window; // en Linux la WebView se incrusta en el gtk::Fixed, no en el Window
        builder.build_gtk(layer)
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = layer;
        builder.build_as_child(window)
    }
}
