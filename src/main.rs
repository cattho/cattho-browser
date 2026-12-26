//! Cattho Browser v0.1 (MVP).
//!
//! Navegador de escritorio ultraligero:
//! - `tao`: ventana y bucle de eventos.
//! - `wry`: WebView nativo (WebView2 en Windows, WebKitGTK en Linux).
//! - Como máximo hay DOS WebViews vivas: la barra de interfaz y la pestaña activa.
//!   Las pestañas inactivas se "duermen": se destruye su WebView y solo queda URL + título.

// En release de Windows no abrimos una consola negra detrás de la ventana.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod events;
mod network;
mod pages;
mod platform;
mod protocol;
mod tabs;
mod webview;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    app::run()
}
