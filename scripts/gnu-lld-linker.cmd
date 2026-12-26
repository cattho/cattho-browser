@echo off
rem Enlazador para x86_64-pc-windows-gnu: usa el gcc de MinGW como driver, pero
rem enlaza con rust-lld (el ld.lld que trae el propio toolchain de Rust).
rem
rem Motivo: el ld de binutils (WinLibs) genera tablas de importacion corruptas en
rem las compilaciones debug/test con los imports raw-dylib de los crates windows-*
rem (el .exe termina con STATUS_ACCESS_VIOLATION 0xC0000005 al arrancar). rust-lld
rem las genera correctamente. Ver .cargo/config.toml.
setlocal EnableExtensions

set "RUSTC_EXE=rustc"
if defined RUSTC set "RUSTC_EXE=%RUSTC%"
for /f "usebackq delims=" %%I in (`"%RUSTC_EXE%" --print sysroot 2^>nul`) do set "SYSROOT=%%I"
if not defined SYSROOT (
    echo gnu-lld-linker: no se pudo obtener el sysroot de rustc 1>&2
    exit /b 1
)

set "GCC_LD=%SYSROOT%\lib\rustlib\x86_64-pc-windows-gnu\bin\gcc-ld"
if not exist "%GCC_LD%\ld.lld.exe" (
    echo gnu-lld-linker: no se encontro "%GCC_LD%\ld.lld.exe" 1>&2
    exit /b 1
)

set "CC_LINK=x86_64-w64-mingw32-gcc"
where "%CC_LINK%" >nul 2>nul
if errorlevel 1 set "CC_LINK=gcc"

"%CC_LINK%" -B"%GCC_LD%" -fuse-ld=lld %*
exit /b %ERRORLEVEL%
