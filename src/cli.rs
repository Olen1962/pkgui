use crate::pkg::ElevacaoPrivilegios;
use crate::ModoTema;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TemaArg {
    Claro,
    Escuro,
    Sistema,
}

impl From<TemaArg> for ModoTema {
    fn from(value: TemaArg) -> Self {
        match value {
            TemaArg::Claro => ModoTema::Claro,
            TemaArg::Escuro => ModoTema::Escuro,
            TemaArg::Sistema => ModoTema::Sistema,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ElevacaoArg {
    Auto,
    Root,
    Pkexec,
    Doas,
    Sudo,
}

impl From<ElevacaoArg> for ElevacaoPrivilegios {
    fn from(value: ElevacaoArg) -> Self {
        match value {
            ElevacaoArg::Auto => ElevacaoPrivilegios::Automatica,
            ElevacaoArg::Root => ElevacaoPrivilegios::RootDireto,
            ElevacaoArg::Pkexec => ElevacaoPrivilegios::Pkexec,
            ElevacaoArg::Doas => ElevacaoPrivilegios::Doas,
            ElevacaoArg::Sudo => ElevacaoPrivilegios::Sudo,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "pkgui",
    about = "PkGUI: Gestor gráfico em egui e auditor de manifestos NOVOS/PARTILHADOS sobre o pkg do FreeBSD"
)]
pub struct Cli {
    #[arg(long, global = true, help = "Simula alterações sem modificar o sistema")]
    pub dry_run: bool,

    #[arg(long, global = true, value_enum, default_value_t = ElevacaoArg::Auto)]
    pub elevate: ElevacaoArg,

    #[arg(long, global = true, help = "Diretório de armazenamento dos manifestos")]
    pub manifest_dir: Option<PathBuf>,

    #[arg(long, global = true, value_enum)]
    pub tema: Option<TemaArg>,

    #[command(subcommand)]
    pub comando: Option<Comando>,
}

#[derive(Debug, Subcommand)]
pub enum Comando {
    /// Inicia a interface gráfica PkGUI em egui (comportamento por omissão)
    Gui,
    /// Instala um pacote via pkg e regista manifesto NOVOS/PARTILHADOS
    Install {
        pacote: String,
        #[arg(long = "home-config", help = "Padrão relativo em $HOME associado ao pacote")]
        home_configs: Vec<String>,
    },
    /// Remove apenas recursos NOVOS, preserva PARTILHADOS e lista $HOME sem apagar
    Remove { pacote: String },
    /// Altera a flag automática (`pkg set -A 0/1`) para proteger pacotes de remoção automática
    SetAuto {
        pacote: String,
        #[arg(long, help = "Define como automático (1); por omissão marca como manual (0)")]
        auto: bool,
    },
    /// Mostra o manifesto, dependências e dependentes reversos do pacote
    Info { pacote: String },
}
