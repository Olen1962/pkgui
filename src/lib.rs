#![allow(dead_code)]

//! Núcleo unificado do `pkgui` (PkGUI + rastreabilidade de manifestos NOVOS/PARTILHADOS).
//!
//! Reexporta `egui_tema_base` (biblioteca base universal em `egui` sem GTK4) preservando
//! `Rgb`, `CorExt`, `ModoTema`, `Tema`, `paleta`, `texto_sobre` e `para_hex_css`,
//! e expõe os módulos integrados do gestor FreeBSD.

pub use egui_tema_base::{
    egui_style, para_hex_css, paleta, texto_sobre, CorExt, ModoTema, PreferenciasApp, Rgb, Tema,
};

pub mod cli;
pub mod fs_ops;
pub mod i18n;
pub mod manifest;
pub mod pkg;
pub mod ui;
