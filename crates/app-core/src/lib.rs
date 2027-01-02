//! Controlador común de la terminal y de la ventana nativa.
pub mod app;
pub mod browser;
pub mod config;
pub mod cover;
pub mod desktop;
pub mod ipc;
pub mod library;
#[cfg(windows)]
mod output;
mod palette;
pub mod queue;
pub mod social;
pub mod stats;
pub mod system;
mod null_sink;
