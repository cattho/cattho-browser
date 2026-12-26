//! En Windows, `wry`/WebView2 enlaza dinámicamente `WebView2Loader.dll`.
//!
//! Cargo deja esa DLL en el `OUT_DIR` de la dependencia `webview2-com-sys`, pero no la copia
//! junto al ejecutable. Sin ella, `cattho-browser.exe` termina al arrancar con
//! `STATUS_DLL_NOT_FOUND` (0xC0000135). Este script la copia a las carpetas de salida.
//!
//! Además compila `assets/windows/cattho.rc` para embeber el icono del ejecutable
//! (Explorer, accesos directos y barra de tareas) usando `windres` (GNU) o `rc` (MSVC).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/windows/cattho.rc");
    println!("cargo:rerun-if-changed=assets/logo/cattho-icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };

    // Icono del archivo .exe. No es crítico: si falla, se avisa y el build continúa.
    embed_windows_icon(&out_dir);

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") | Ok("arm64ec") => "x64",
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => return,
    };

    // OUT_DIR tiene una de estas dos formas según la versión de Cargo:
    //   <target>/<perfil>/build/<paquete>/<hash>/out   (Cargo reciente)
    //   <target>/<perfil>/build/<paquete>-<hash>/out   (Cargo clásico)
    // En ambas, el directorio `build` es un ancestro de OUT_DIR y su padre es el perfil.
    let Some(build_dir) = out_dir
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
    else {
        return;
    };
    let Some(profile_dir) = build_dir.parent() else {
        return;
    };

    let Some(loader) = find_loader(build_dir, arch) else {
        println!(
            "cargo:warning=No se encontro WebView2Loader.dll para {arch} en {}; \
             si el ejecutable no arranca, revisa la instalacion de webview2-com-sys.",
            build_dir.display()
        );
        return;
    };

    // Junto al ejecutable (`target/release/cattho-browser.exe`), en `deps/` (tests)
    // y en el OUT_DIR del paquete (arnes de tests en algunas versiones de Cargo).
    for dest_dir in [
        profile_dir.to_path_buf(),
        profile_dir.join("deps"),
        out_dir.clone(),
    ] {
        if let Err(error) = fs::create_dir_all(&dest_dir) {
            println!(
                "cargo:warning=No se pudo crear {}: {error}",
                dest_dir.display()
            );
            continue;
        }
        let dest = dest_dir.join("WebView2Loader.dll");
        if dest != loader {
            if let Err(error) = fs::copy(&loader, &dest) {
                println!(
                    "cargo:warning=No se pudo copiar WebView2Loader.dll a {}: {error}",
                    dest.display()
                );
            }
        }
    }
}

/// Compila `assets/windows/cattho.rc` (icono del .exe) y lo enlaza solo al binario `cattho-browser`.
///
/// - Toolchain GNU: `windres -O coff` produce un objeto COFF con la sección `.rsrc`.
/// - Toolchain MSVC: `rc.exe` produce un `.res` que `link.exe` acepta como entrada.
///
/// Si la herramienta no está disponible se emite un warning y el build sigue sin icono de
/// archivo (la ventana igual usa el RGBA embebido en Rust vía `tao::icon::Icon::from_rgba`).
fn embed_windows_icon(out_dir: &Path) {
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("Cargo define CARGO_MANIFEST_DIR"));
    let rc_path = manifest_dir
        .join("assets")
        .join("windows")
        .join("cattho.rc");
    let icon_dir = manifest_dir.join("assets").join("logo");

    let (program, artifact, args) = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let artifact = out_dir.join("cattho-icon.res");
        let program = env::var("RC").unwrap_or_else(|_| "rc.exe".to_string());
        let args = vec![
            "/nologo".to_string(),
            "/fo".to_string(),
            artifact.display().to_string(),
            "/i".to_string(),
            icon_dir.display().to_string(),
            rc_path.display().to_string(),
        ];
        (program, artifact, args)
    } else {
        let artifact = out_dir.join("cattho-icon.o");
        let program = env::var("WINDRES").unwrap_or_else(|_| "windres".to_string());
        let args = vec![
            "--include-dir".to_string(),
            icon_dir.display().to_string(),
            "-O".to_string(),
            "coff".to_string(),
            "-o".to_string(),
            artifact.display().to_string(),
            rc_path.display().to_string(),
        ];
        (program, artifact, args)
    };

    match Command::new(&program).args(&args).output() {
        Ok(output) if output.status.success() => {
            println!(
                "cargo:rustc-link-arg-bin=cattho-browser={}",
                artifact.display()
            );
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            println!(
                "cargo:warning=No se pudo compilar el icono de Windows con {program}: {}",
                stderr.trim()
            );
        }
        Err(error) => {
            println!(
                "cargo:warning=No se encontro {program} para embeber el icono del ejecutable \
                 ({error}); se enlazara sin icono de archivo."
            );
        }
    }
}

/// Busca `WebView2Loader.dll` dentro del `OUT_DIR` de cualquier compilación de `webview2-com-sys`.
fn find_loader(build_dir: &Path, arch: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(build_dir).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("webview2-com-sys")
        })
        .flat_map(|entry| {
            // Cargo clásico: webview2-com-sys-<hash>/out/<arch>/WebView2Loader.dll
            // Cargo reciente: webview2-com-sys/<hash>/out/<arch>/WebView2Loader.dll
            let direct = entry.path().join("out");
            let mut outs = vec![direct];
            if let Ok(children) = fs::read_dir(entry.path()) {
                outs.extend(
                    children
                        .flatten()
                        .map(|child| child.path().join("out"))
                        .filter(|out| out.is_dir()),
                );
            }
            outs
        })
        .map(|out| out.join(arch).join("WebView2Loader.dll"))
        .filter(|path| path.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}
