<div align="center">

# Cattho Browser

Navegador de escritorio ultraligero construido en **Rust** sobre **WebView2**.\
Minimalista, rápido, sin telemetría ni procesos en segundo plano innecesarios.

![Cattho Browser en funcionamiento](assets/images/cattho-browser-image.png)Ñ

</div>

---

## ¿Por qué Cattho?

Los navegadores modernos suelen arrastrar decenas de procesos, barras laterales, widgets y telemetría que castigan equipos con recursos modestos. **Cattho Browser** separa la carcasa (*shell*) en Rust del motor de renderizado nativo del sistema operativo para mantener el consumo de memoria y CPU lo más bajo posible.

- **Ultraligero:** interfaz oscura estática de 78 px de altura (106 px con la barra de marcadores), sin animaciones, transiciones, filtros ni `backdrop-filter`.
- **Barra de título personalizada:** pestañas y controles de ventana integrados en una sola fila (estilo Opera GX / Chrome).
- **Arquitectura modular en Rust:** gestión de pestañas y capa de red preparadas para bloqueo de rastreadores (*Chain of Responsibility*) y suspensión de pestañas inactivas (*Tab Sleeping*).
- **Multimedia sin cortes:** hasta dos pestañas que estén reproduciendo audio o vídeo siguen vivas pero ocultas al cambiar de pestaña, para que la reproducción no se pause. El resto se duerme y libera su WebView como siempre. Se puede desactivar desde Opciones.
- **Marcadores:** estrella para marcar la página actual, barra de marcadores opcional e importación desde archivos HTML de Chrome, Edge, Firefox u Opera (formato Netscape). Los marcadores solo admiten `http`/`https` y se guardan en `bookmarks.json`.
- **Menú de opciones:** panel desplegable dentro de la propia barra (nueva pestaña, marcadores, preferencias y salir), sin WebViews adicionales.

### Dónde se guardan los datos

`settings.json` y `bookmarks.json` viven en la carpeta de configuración del usuario:

- Windows: `%APPDATA%\Cattho`
- Linux: `$XDG_CONFIG_HOME/cattho` o `~/.config/cattho`
- macOS: `~/Library/Application Support/Cattho`

Se puede forzar otra carpeta con la variable de entorno `CATTHO_DATA_DIR` (modo portable o pruebas).

---

## Benchmarks locales (v1.0)

Pruebas realizadas en el mismo equipo de escritorio (**Windows 11**, **AMD Ryzen 3 3200G**, **16 GB RAM**) comparando Cattho Browser v1.0 frente a Opera GX y Google Chrome.

### Consumo de memoria (Google cargado)
| Navegador | Procesos | Memoria RAM | CPU en reposo |
| :--- | :---: | :---: | :---: |
| **Cattho Browser** | 8 | **141,4 MB** | **0%** |
| Opera GX | 15 | 522,1 MB | 0,4% |

*(En arranque con dos pestañas vacías, Cattho registra **95,3 MB** frente a los **1.635,8 MB** de Opera GX en sesión habitual).*

### Speedometer 3.0 (puntaje más alto es mejor)
| Navegador | Puntaje | Variación |
| :--- | :---: | :---: |
| **Cattho Browser** | **18.6** | ± 1.2 |
| Opera GX | 17.7 | ± 0.88 |
| Google Chrome | 17.1 | ± 1.3 |

---

## Compilar desde el código fuente

Requiere tener instalado **Rust** (con `cargo`) y el runtime de **WebView2** (incluido por defecto en Windows 11).

```bash
git clone https://github.com/cattho/cattho-browser.git
cd cattho-browser
cargo build --release
```

## Cómo ejecutarlo

- **Ejecutable ya compilado (release):**
  ```powershell
  .\target\release\cattho-browser.exe
  ```
- **Recompilar y ejecutar:**
  ```powershell
  cargo build --release
  .\target\release\cattho-browser.exe
  ```
- **Modo desarrollo (compila y ejecuta en un paso):**
  ```powershell
  cargo run
  ```

Si quieres probar sin tocar tus marcadores y ajustes reales, usa una carpeta temporal:

```powershell
$env:CATTHO_DATA_DIR = "$env:TEMP\cattho-pruebas"
.\target\release\cattho-browser.exe
```

Para ejecutar las pruebas:

```bash
cargo test
```
