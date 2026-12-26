# Icono y lanzador en Linux

La app fija el icono de ventana en tiempo de ejecución (`WindowBuilder::with_window_icon`
con `assets/logo/cattho-icon-256.rgba`) y registra el `app_id` / `StartupWMClass`
`cattho-browser`. Para que el lanzador, el dock y el selector de tareas usen el icono
fuera de la ventana:

```sh
# Iconos (generados por scripts/logo/build_assets.mjs)
install -Dm644 assets/logo/cattho-icon-256.png \
  ~/.local/share/icons/hicolor/256x256/apps/cattho-browser.png
install -Dm644 assets/logo/cattho-icon-512.png \
  ~/.local/share/icons/hicolor/512x512/apps/cattho-browser.png

# Lanzador
install -Dm644 assets/linux/cattho-browser.desktop \
  ~/.local/share/applications/cattho-browser.desktop
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

`Exec=cattho-browser` da por hecho que el binario está en el `PATH`; si no, ajusta esa
línea a la ruta absoluta del ejecutable.
