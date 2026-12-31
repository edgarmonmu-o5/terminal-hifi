//! Punto de entrada independiente: doble clic sin consola en Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod desktop;

#[cfg(windows)]
fn main() {
    if let Err(error) = desktop::run() {
        desktop::report(&error);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("La ventana nativa requiere Windows. Usa terminal-hifi para reproducir en Linux.");
    std::process::exit(1);
}
