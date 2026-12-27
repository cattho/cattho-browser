//! Cattho Browser v0.1 (MVP).
//!
//! Navegador de escritorio ultraligero:
//! - `tao`: ventana y bucle de eventos.
//! - `wry`: WebView nativo (WebView2 en Windows, WebKitGTK en Linux).
//! - Como norma hay DOS WebViews vivas: la barra de interfaz y la pestaña activa.
//!   Las pestañas inactivas se "duermen": se destruye su WebView y solo queda URL + título.
//!   Excepción controlada (máximo 2): las pestañas que reproducen audio/video siguen vivas
//!   pero ocultas para que la reproducción no se pause al cambiar de pestaña.

// En release de Windows no abrimos una consola negra detrás de la ventana.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod bookmarks;
mod events;
mod network;
mod pages;
mod platform;
mod protocol;
mod settings;
mod storage;
mod tabs;
mod webview;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    app::run()
}
