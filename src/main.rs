use clap::Parser;
use pkgui::cli::{Cli, Comando};
use pkgui::fs_ops::{executar_remocao_novos, inspecionar_home_configs};
use pkgui::i18n;
use pkgui::manifest::{
    OperacaoPacoteLote, PlanoLote, PoliticaHome, RecursoCandidato, RepositorioManifestos,
    TipoRecurso,
};
use pkgui::pkg::{
    collect_cascade_removal_impact, install_package_with, list_all_installed_files,
    list_installed_packages, package_details, remove_package_with, set_package_automatic_with,
    ElevacaoPrivilegios, Package,
};
use pkgui::ui::executar_gui;
use pkgui::ModoTema;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

fn main() {
    // Tem de correr antes de arrancar threads gráficas: setlocale() não é thread-safe.
    i18n::init();

    let cli = Cli::parse();
    let dir_manifestos = cli
        .manifest_dir
        .unwrap_or_else(RepositorioManifestos::diretorio_padrao);
    let repo = RepositorioManifestos::new(dir_manifestos);
    let elevacao: ElevacaoPrivilegios = cli.elevate.into();
    let modo_tema: Option<ModoTema> = cli.tema.map(Into::into);

    match cli.comando.unwrap_or(Comando::Gui) {
        Comando::Gui => {
            if let Err(err) = executar_gui(repo, modo_tema, cli.dry_run, elevacao) {
                eprintln!("Erro ao iniciar interface egui: {err}");
                std::process::exit(1);
            }
        }
        Comando::Install {
            pacote,
            home_configs,
        } => {
            if let Err(err) = cmd_install(&repo, &pacote, home_configs, cli.dry_run, elevacao) {
                eprintln!("Erro em install: {err}");
                std::process::exit(1);
            }
        }
        Comando::Remove { pacote } => {
            if let Err(err) = cmd_remove(&repo, &pacote, cli.dry_run, elevacao) {
                eprintln!("Erro em remove: {err}");
                std::process::exit(1);
            }
        }
        Comando::SetAuto { pacote, auto } => {
            match set_package_automatic_with(&pacote, auto, cli.dry_run, elevacao) {
                Ok(out) => {
                    if !out.trim().is_empty() {
                        println!("{out}");
                    }
                    let modo = if auto { "automático (1)" } else { "manual (0)" };
                    println!("{pacote} marcado como {modo}.");
                }
                Err(err) => {
                    eprintln!("Erro em set-auto: {err}");
                    std::process::exit(1);
                }
            }
        }
        Comando::Info { pacote } => {
            if let Err(err) = cmd_info(&repo, &pacote) {
                eprintln!("Erro em info: {err}");
                std::process::exit(1);
            }
        }
    }
}

fn reconciliar_estado_real_pkg(
    repo: &RepositorioManifestos,
    alvos: &[String],
    home_por_alvo: &HashMap<String, Vec<String>>,
    instalados_antes: &HashMap<String, Package>,
) -> Result<PlanoLote, Box<dyn std::error::Error>> {
    let manifestos = repo.carregar_todos()?;
    let instalados_agora = list_installed_packages()?;
    let mapa_agora: HashMap<String, Package> = instalados_agora
        .into_iter()
        .map(|p| (p.name.clone(), p))
        .collect();
    let ficheiros_reais = list_all_installed_files().unwrap_or_default();

    let mut removidos = Vec::new();
    for nome in manifestos.keys() {
        if !mapa_agora.contains_key(nome) {
            removidos.push(nome.clone());
        }
    }

    let mut candidatos_atualizacao = BTreeSet::new();
    for a in alvos {
        if mapa_agora.contains_key(a) {
            candidatos_atualizacao.insert(a.clone());
        }
    }
    for (nome, pkg_now) in &mapa_agora {
        let alterado_vs_antes = instalados_antes.get(nome).is_some_and(|ant| {
            ant.version != pkg_now.version
                || ant.origin != pkg_now.origin
                || ant.installed_at != pkg_now.installed_at
        });
        let novo_pacote = !instalados_antes.is_empty() && !instalados_antes.contains_key(nome);
        let difere_do_manifesto = manifestos.get(nome).is_some_and(|man| {
            let paths_man: BTreeSet<&PathBuf> =
                man.todos_recursos().map(|r| &r.caminho).collect();
            let paths_reais_opt = ficheiros_reais.get(nome);
            man.versao != pkg_now.version
                || man.origem_ports != pkg_now.origin
                || paths_reais_opt
                    .is_some_and(|pr| pr.iter().collect::<BTreeSet<_>>() != paths_man)
        });
        if alterado_vs_antes || novo_pacote || difere_do_manifesto {
            candidatos_atualizacao.insert(nome.clone());
        }
    }

    let mut ops = Vec::with_capacity(candidatos_atualizacao.len());
    for nome in candidatos_atualizacao {
        let Some(pkg_now) = mapa_agora.get(&nome) else {
            continue;
        };
        let files = if let Some(lista) = ficheiros_reais.get(&nome) {
            lista.clone()
        } else {
            package_details(&nome, true)?.files
        };
        let candidatos = files
            .into_iter()
            .map(|caminho| RecursoCandidato {
                caminho,
                natureza: TipoRecurso::Ficheiro,
            })
            .collect();
        let home_configs = home_por_alvo.get(&nome).cloned().unwrap_or_default();
        ops.push(OperacaoPacoteLote {
            pacote: pkg_now.name.clone(),
            versao: pkg_now.version.clone(),
            origem_ports: pkg_now.origin.clone(),
            candidatos,
            home_configs,
            politica_home: PoliticaHome::PreservarEFundir,
        });
    }

    Ok(repo.reconciliar_lote(&removidos, ops, true)?)
}

fn cmd_install(
    repo: &RepositorioManifestos,
    pacote: &str,
    home_configs: Vec<String>,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> Result<(), Box<dyn std::error::Error>> {
    let instalados_antes: HashMap<String, Package> = if dry_run {
        HashMap::new()
    } else {
        list_installed_packages()
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.name.clone(), p))
            .collect()
    };

    let saida_pkg = install_package_with(pacote, dry_run, elevacao)?;
    println!("{saida_pkg}");

    if dry_run {
        println!("[Simulação / --dry-run] Nenhuma alteração foi gravada em disco ou nos manifestos.");
        return Ok(());
    }

    let mut home_por_alvo = HashMap::new();
    home_por_alvo.insert(pacote.to_string(), home_configs);
    let lote = reconciliar_estado_real_pkg(
        repo,
        &[pacote.to_string()],
        &home_por_alvo,
        &instalados_antes,
    )?;

    if let Some(plano) = lote.instalados_ou_atualizados.iter().find(|p| p.pacote == pacote) {
        println!(
            "Manifesto reconciliado para {}: {} NOVOS, {} PARTILHADOS ({} removidos do manifesto).",
            plano.pacote,
            plano.criados_como_novos.len(),
            plano.promovidos_a_partilhados.len(),
            plano.recursos_removidos.len()
        );
    }
    Ok(())
}

fn cmd_remove(
    repo: &RepositorioManifestos,
    pacote: &str,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> Result<(), Box<dyn std::error::Error>> {
    let manifestos = repo.carregar_todos_somente_leitura()?;
    let padroes_home = manifestos
        .get(pacote)
        .map(|m| m.home_configs.clone())
        .unwrap_or_default();
    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    let encontrados_home = home_dir
        .as_deref()
        .map(|h| inspecionar_home_configs(h, &padroes_home))
        .unwrap_or_default();

    let cascata = collect_cascade_removal_impact(pacote).unwrap_or_default();
    let mut alvos_remocao = vec![pacote.to_string()];
    for (dep, _) in &cascata {
        if manifestos.contains_key(dep) && !alvos_remocao.contains(dep) {
            alvos_remocao.push(dep.clone());
        }
    }

    let plano = repo.processar_remocao(pacote, encontrados_home, false)?;

    if !cascata.is_empty() {
        let nomes: Vec<String> = cascata.into_iter().map(|(n, _)| n).collect();
        println!(
            "Aviso: `pkg delete` removerá em cascata: {}",
            nomes.join(", ")
        );
    }

    if let Ok(det) = package_details(pacote, true) {
        if !det.required_by.is_empty() {
            let nomes: Vec<String> = det.required_by.into_iter().map(|(n, _)| n).collect();
            println!(
                "Aviso: dependentes reversos registados no pkg: {}",
                nomes.join(", ")
            );
        }
        if !det.lib_share_paths.is_empty() {
            println!("Caminhos em lib/share do pacote: {}", det.lib_share_paths.len());
        }
    }

    if dry_run {
        let logs_fs = executar_remocao_novos(&plano.remover_novos, home_dir.as_deref(), true)?;
        for linha in logs_fs {
            println!("{linha}");
        }
        println!(
            "Preservados em PARTILHADOS: {} · Regressam a NOVOS: {}",
            plano.preservar_partilhados.len(),
            plano.despromover_para_novos.len()
        );
        if !plano.home_manual.is_empty() {
            println!("Configurações em $HOME preservadas para decisão manual:");
            for h in &plano.home_manual {
                println!("  - {}", h.display());
            }
        }
        let saida_pkg = remove_package_with(pacote, true, elevacao)?;
        println!("{saida_pkg}");
        return Ok(());
    }

    let instalados_antes: HashMap<String, Package> = list_installed_packages()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.name.clone(), p))
        .collect();

    let saida_pkg = remove_package_with(pacote, false, elevacao)?;
    println!("{saida_pkg}");

    let _ = reconciliar_estado_real_pkg(repo, &[], &HashMap::new(), &instalados_antes)?;
    let logs_fs = executar_remocao_novos(&plano.remover_novos, home_dir.as_deref(), false)?;
    for linha in logs_fs {
        println!("{linha}");
    }
    println!(
        "Preservados em PARTILHADOS: {} · Regressam a NOVOS: {}",
        plano.preservar_partilhados.len(),
        plano.despromover_para_novos.len()
    );
    if !plano.home_manual.is_empty() {
        println!("Configurações em $HOME preservadas para decisão manual:");
        for h in &plano.home_manual {
            println!("  - {}", h.display());
        }
    }
    Ok(())
}

fn cmd_info(repo: &RepositorioManifestos, pacote: &str) -> Result<(), Box<dyn std::error::Error>> {
    let todos = repo.carregar_todos()?;
    let m = todos
        .get(pacote)
        .ok_or_else(|| format!("Manifesto não encontrado para {pacote}"))?;

    println!("Pacote: {} ({}) [{}]", m.pacote, m.versao, m.origem_ports);
    println!("  NOVOS ({}):", m.novos.len());
    for n in &m.novos {
        println!("    + {}", n.caminho.display());
    }
    println!("  PARTILHADOS ({}):", m.partilhados.len());
    for p in &m.partilhados {
        let refs: Vec<String> = p.referenced_by.iter().cloned().collect();
        println!("    * {} (refs: {})", p.caminho.display(), refs.join(", "));
    }
    if !m.home_configs.is_empty() {
        println!("  $HOME (não gerido automaticamente):");
        for h in &m.home_configs {
            println!("    ~/{h}");
        }
    }
    Ok(())
}
