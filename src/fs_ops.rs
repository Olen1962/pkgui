use crate::manifest::{EntradaRecurso, EstadoRecurso, TipoRecurso};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ErroFs {
    #[error("Operação proibida: nunca é permitido apagar automaticamente dados em $HOME ({0})")]
    ProibidoApagarHome(PathBuf),
    #[error("Operação proibida: nunca é permitido apagar ficheiros do sistema de gestão pkg ({0})")]
    ProibidoCaminhoPkg(PathBuf),
    #[error("Caminho inválido ou não absoluto: {0}")]
    CaminhoInvalido(PathBuf),
    #[error("Recurso '{0}' não pertence a NOVOS; remoção recusada por segurança")]
    NaoExclusivoNovos(PathBuf),
    #[error("Erro de I/O em {caminho}: {origem}")]
    Io {
        caminho: PathBuf,
        #[source]
        origem: std::io::Error,
    },
}

fn eh_caminho_sistema_pkg(caminho: &Path) -> bool {
    const PREFIXOS_PKG: &[&str] = &[
        "/var/db/pkg",
        "/var/cache/pkg",
        "/usr/sbin/pkg",
        "/usr/local/sbin/pkg",
        "/usr/local/etc/pkg",
        "/usr/local/etc/pkg.conf",
    ];
    PREFIXOS_PKG
        .iter()
        .map(Path::new)
        .any(|p| caminho == p || caminho.starts_with(p))
}

/// Valida que um caminho de sistema é absoluto, normalizado, externo a `$HOME` e não pertence ao `pkg`.
pub fn validar_caminho_sistema(caminho: &Path, home_dir: Option<&Path>) -> Result<(), ErroFs> {
    if !caminho.is_absolute() {
        return Err(ErroFs::CaminhoInvalido(caminho.to_path_buf()));
    }
    if caminho.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ErroFs::CaminhoInvalido(caminho.to_path_buf()));
    }
    if eh_caminho_sistema_pkg(caminho) {
        return Err(ErroFs::ProibidoCaminhoPkg(caminho.to_path_buf()));
    }
    if let Some(home) = home_dir {
        if caminho == home || caminho.starts_with(home) {
            return Err(ErroFs::ProibidoApagarHome(caminho.to_path_buf()));
        }
    }
    Ok(())
}

/// Descobre ficheiros/diretórios existentes em `$HOME` associados aos padrões do manifesto,
/// exclusivamente para apresentação e decisão manual do utilizador.
pub fn inspecionar_home_configs(home_dir: &Path, padroes: &[String]) -> Vec<PathBuf> {
    padroes
        .iter()
        .map(|rel| {
            let limpo = rel.trim_start_matches("~/").trim_start_matches('/');
            home_dir.join(limpo)
        })
        .filter(|p| p.exists())
        .collect()
}

/// Acrescenta um bloco delimitado por marcadores únicos num ficheiro existente sem alterar
/// outros blocos do mesmo ficheiro.
pub fn aplicar_acrescimo_marcado(
    caminho: &Path,
    marcador_id: &str,
    conteudo: &str,
    home_dir: Option<&Path>,
) -> Result<(), ErroFs> {
    validar_caminho_sistema(caminho, home_dir)?;
    let inicio = format!("# >>> pkgtrace:{marcador_id} >>>");
    let fim = format!("# <<< pkgtrace:{marcador_id} <<<");

    let existente = if caminho.exists() {
        fs::read_to_string(caminho).map_err(|origem| ErroFs::Io {
            caminho: caminho.to_path_buf(),
            origem,
        })?
    } else {
        String::new()
    };

    if existente.contains(&inicio) {
        return Ok(());
    }

    let mut novo_texto = existente;
    if !novo_texto.is_empty() && !novo_texto.ends_with('\n') {
        novo_texto.push('\n');
    }
    novo_texto.push_str(&format!("{inicio}\n{}\n{fim}\n", conteudo.trim_end()));

    escrever_atomico(caminho, novo_texto.as_bytes())
}

/// Reverte apenas o bloco delimitado por `marcador_id` sem afetar restantes linhas ou blocos.
pub fn reverter_acrescimo_marcado(
    caminho: &Path,
    marcador_id: &str,
    home_dir: Option<&Path>,
) -> Result<bool, ErroFs> {
    validar_caminho_sistema(caminho, home_dir)?;
    if !caminho.exists() {
        return Ok(false);
    }

    let inicio = format!("# >>> pkgtrace:{marcador_id} >>>");
    let fim = format!("# <<< pkgtrace:{marcador_id} <<<");

    let original = fs::read_to_string(caminho).map_err(|origem| ErroFs::Io {
        caminho: caminho.to_path_buf(),
        origem,
    })?;

    let mut resultado = Vec::new();
    let mut dentro_bloco = false;
    let mut removeu = false;

    for linha in original.lines() {
        if linha.trim() == inicio {
            dentro_bloco = true;
            removeu = true;
            continue;
        }
        if dentro_bloco && linha.trim() == fim {
            dentro_bloco = false;
            continue;
        }
        if !dentro_bloco {
            resultado.push(linha);
        }
    }

    if removeu {
        let mut final_str = resultado.join("\n");
        if !final_str.is_empty() {
            final_str.push('\n');
        }
        escrever_atomico(caminho, final_str.as_bytes())?;
    }
    Ok(removeu)
}

/// Remove com segurança apenas recursos marcados como [`EstadoRecurso::Novos`].
pub fn executar_remocao_novos(
    entradas: &[EntradaRecurso],
    home_dir: Option<&Path>,
    dry_run: bool,
) -> Result<Vec<String>, ErroFs> {
    let mut log = Vec::new();

    for entrada in entradas {
        if entrada.estado != EstadoRecurso::Novos {
            return Err(ErroFs::NaoExclusivoNovos(entrada.caminho.clone()));
        }
        validar_caminho_sistema(&entrada.caminho, home_dir)?;

        match &entrada.natureza {
            TipoRecurso::AcrescimoFicheiro { marcador_id, .. } => {
                if dry_run {
                    log.push(format!(
                        "[DRY-RUN] Reverteria bloco '{marcador_id}' em {}",
                        entrada.caminho.display()
                    ));
                } else if reverter_acrescimo_marcado(&entrada.caminho, marcador_id, home_dir)? {
                    log.push(format!(
                        "Revertido bloco '{marcador_id}' em {}",
                        entrada.caminho.display()
                    ));
                }
            }
            TipoRecurso::Ficheiro => {
                if dry_run {
                    log.push(format!("[DRY-RUN] Removeria ficheiro {}", entrada.caminho.display()));
                } else if entrada.caminho.exists() {
                    fs::remove_file(&entrada.caminho).map_err(|origem| ErroFs::Io {
                        caminho: entrada.caminho.clone(),
                        origem,
                    })?;
                    log.push(format!("Removido ficheiro {}", entrada.caminho.display()));
                }
            }
            TipoRecurso::Diretorio => {
                if dry_run {
                    log.push(format!(
                        "[DRY-RUN] Removeria diretório (se vazio) {}",
                        entrada.caminho.display()
                    ));
                } else if entrada.caminho.exists() {
                    // `remove_dir` só apaga se o diretório estiver vazio — nunca apaga conteúdo não rastreado.
                    if let Ok(()) = fs::remove_dir(&entrada.caminho) {
                        log.push(format!("Removido diretório vazio {}", entrada.caminho.display()));
                    }
                }
            }
        }
    }

    Ok(log)
}

fn escrever_atomico(destino: &Path, dados: &[u8]) -> Result<(), ErroFs> {
    let dir = destino
        .parent()
        .ok_or_else(|| ErroFs::CaminhoInvalido(destino.to_path_buf()))?;
    let temp = dir.join(format!(
        ".pkgtrace.tmp.{}.{}",
        destino
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file"),
        std::process::id()
    ));

    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
        .map_err(|origem| ErroFs::Io {
            caminho: temp.clone(),
            origem,
        })?;
    f.write_all(dados).map_err(|origem| ErroFs::Io {
        caminho: temp.clone(),
        origem,
    })?;
    f.sync_all().map_err(|origem| ErroFs::Io {
        caminho: temp.clone(),
        origem,
    })?;
    drop(f);

    fs::rename(&temp, destino).map_err(|origem| ErroFs::Io {
        caminho: destino.to_path_buf(),
        origem,
    })?;
    Ok(())
}
