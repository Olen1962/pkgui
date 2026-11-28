use crate::egui_style::{
    aplicar_estilo_universal, botao_destaque, botao_neutro, botao_perigo, cartao_frame,
    linha_separadora,
};
use crate::fs_ops::inspecionar_home_configs;
use crate::i18n::{self, tr, tr_fmt, Locale};
use crate::manifest::{
    ManifestoPacote, OperacaoPacoteLote, PlanoLote, PlanoRemocao, PoliticaHome, RecursoCandidato,
    RepositorioManifestos, TipoRecurso,
};
use crate::pkg::{
    self, build_available_search_index, build_installed_search_index,
    collect_cascade_removal_impact, extract_package_man_pages, is_critical_package,
    list_all_installed_files, list_available_packages, list_installed_names,
    list_installed_packages, list_orphan_packages, list_upgrades, package_details,
    read_local_man_command, read_man_page_by_path, refresh_repositories_with,
    reinstall_package_with, remove_packages_with, search_installed_binaries,
    search_provides_packages, set_package_automatic_with, upgrade_all_packages_with,
    upgrade_package_with, ElevacaoPrivilegios, ManPageRef, Package, PackageDetails,
    PackageSearchIndex,
};
use crate::{CorExt, ModoTema, PreferenciasApp, Tema};
use eframe::egui::{self, Align, Align2, CornerRadius, Layout, Margin, RichText, Sense, Stroke};
use egui_phosphor::regular as icons;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vista {
    Instalados,
    Disponiveis,
    Atualizacoes,
    Orfaos,
}

impl Vista {
    fn titulo(self) -> String {
        match self {
            Vista::Instalados => tr("Installed Packages"),
            Vista::Disponiveis => tr("Available Packages"),
            Vista::Atualizacoes => tr("Available Updates"),
            Vista::Orfaos => tr("Orphan Packages"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FiltroManifesto {
    Todos,
    Novos,
    Partilhados,
    Home,
}

#[derive(Clone)]
struct ConfirmacaoRemocao {
    pacote: String,
    plano: Option<PlanoRemocao>,
    cascata: Vec<(String, bool)>,
    confirmado_cascata: bool,
}

struct ManualModalState {
    pacote: String,
    paginas: Vec<ManPageRef>,
    pagina_ativa: Option<usize>,
    comando_pesquisa: String,
    filtro_texto: String,
    titulo_atual: String,
    conteudo: String,
    erro: Option<String>,
}

enum ResultadoTarefa {
    OperacaoConcluida {
        aviso: Option<String>,
        erro: Option<String>,
        manifestos: Option<BTreeMap<String, ManifestoPacote>>,
        instalados: Option<Vec<Package>>,
        installed_names: Option<HashSet<String>>,
        limpar_cache_disponiveis: bool,
        fechar_detalhes: bool,
        recarregar_vista: bool,
        atualizar_auto_detalhe: Option<(String, bool)>,
    },
    DisponiveisCarregados {
        resultado: Result<(Vec<Package>, HashSet<String>, PackageSearchIndex), String>,
    },
}

struct TarefaEmCurso {
    titulo: String,
    detalhe: String,
    inicio: Instant,
    rx: Receiver<ResultadoTarefa>,
}

pub struct Settings {
    pub lang: Option<Locale>,
    pub modo_tema: ModoTema,
}

fn settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("pkgui").join("settings.conf"))
}

pub fn load_settings() -> Settings {
    let mut settings = Settings {
        lang: None,
        modo_tema: ModoTema::Claro,
    };
    let Some(path) = settings_path() else {
        return settings;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return settings;
    };
    for line in text.lines() {
        if let Some((k, v)) = line.trim().split_once('=') {
            let val = v.trim();
            match k.trim() {
                "lang" | "language" => {
                    settings.lang = match val {
                        "auto" | "" => None,
                        other => Locale::from_code(other),
                    };
                }
                "theme" => {
                    settings.modo_tema = match val {
                        "dark" | "escuro" => ModoTema::Escuro,
                        "system" | "sistema" => ModoTema::Sistema,
                        _ => ModoTema::Claro,
                    };
                }
                _ => {}
            }
        }
    }
    settings
}

fn persist_settings(lang: Option<Locale>, modo_tema: ModoTema) {
    let Some(path) = settings_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let lang_str = lang.map(|l| l.code()).unwrap_or_else(|| "auto".to_string());
    let theme_str = match modo_tema {
        ModoTema::Claro => "light",
        ModoTema::Escuro => "dark",
        ModoTema::Sistema => "system",
    };
    let _ = std::fs::write(path, format!("lang={lang_str}\ntheme={theme_str}\n"));
}

fn detectar_home_configs_para(pacote: &str) -> Vec<String> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let nome_lower = pacote.to_ascii_lowercase();
    let candidatos = [format!(".config/{nome_lower}"), format!(".{nome_lower}")];
    candidatos
        .into_iter()
        .filter(|rel| home.join(rel).exists())
        .collect()
}

fn registar_manifesto_sync(
    repo: &RepositorioManifestos,
    nome: &str,
) -> Result<(usize, usize), String> {
    let detalhes = package_details(nome, true).map_err(|e| e.to_string())?;
    let candidatos: Vec<RecursoCandidato> = detalhes
        .files
        .into_iter()
        .map(|caminho| RecursoCandidato {
            caminho,
            natureza: TipoRecurso::Ficheiro,
        })
        .collect();
    let home_configs = detectar_home_configs_para(&detalhes.name);
    let lote = repo
        .reconciliar_lote(
            &[],
            vec![OperacaoPacoteLote {
                pacote: detalhes.name.clone(),
                versao: detalhes.version,
                origem_ports: detalhes.origin,
                candidatos,
                home_configs,
                politica_home: PoliticaHome::PreservarEFundir,
            }],
            true,
        )
        .map_err(|e| e.to_string())?;
    let plano = lote.instalados_ou_atualizados.into_iter().next();
    Ok(plano
        .map(|p| {
            (
                p.criados_como_novos.len(),
                p.promovidos_a_partilhados.len(),
            )
        })
        .unwrap_or((0, 0)))
}

fn reconciliar_estado_real_pkg(
    repo: &RepositorioManifestos,
    alvos: &[String],
    instalados_antes: &HashMap<String, Package>,
) -> Result<PlanoLote, String> {
    let manifestos = repo.carregar_todos().map_err(|e| e.to_string())?;
    let instalados_agora = list_installed_packages().map_err(|e| e.to_string())?;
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
            package_details(&nome, true)
                .map_err(|e| e.to_string())?
                .files
        };
        let candidatos = files
            .into_iter()
            .map(|caminho| RecursoCandidato {
                caminho,
                natureza: TipoRecurso::Ficheiro,
            })
            .collect();
        let home_configs = detectar_home_configs_para(&pkg_now.name);
        ops.push(OperacaoPacoteLote {
            pacote: pkg_now.name.clone(),
            versao: pkg_now.version.clone(),
            origem_ports: pkg_now.origin.clone(),
            candidatos,
            home_configs,
            politica_home: PoliticaHome::PreservarEFundir,
        });
    }

    repo.reconciliar_lote(&removidos, ops, true)
        .map_err(|e| e.to_string())
}

fn ordenar_instalados_mais_recentes(
    pacotes: &mut [Package],
    manifestos: &BTreeMap<String, ManifestoPacote>,
) {
    pacotes.sort_by(|a, b| {
        let ts_a = a.installed_at.or_else(|| {
            manifestos
                .get(&a.name)
                .map(|m| m.atualizado_em.timestamp().max(0) as u64)
        });
        let ts_b = b.installed_at.or_else(|| {
            manifestos
                .get(&b.name)
                .map(|m| m.atualizado_em.timestamp().max(0) as u64)
        });
        ts_b.cmp(&ts_a).then_with(|| a.name.cmp(&b.name))
    });
}

pub struct PkGuiApp {
    prefs: PreferenciasApp,
    lang: Option<Locale>,
    vista: Vista,
    repo: RepositorioManifestos,
    elevacao: ElevacaoPrivilegios,
    dry_run: bool,
    pesquisa: String,

    pacotes: Vec<Package>,
    installed_names: HashSet<String>,
    automatic_map: HashMap<String, bool>,
    available_cache: Option<Vec<Package>>,
    manifestos: BTreeMap<String, ManifestoPacote>,
    selecionado: Option<String>,

    search_index_instalados: PackageSearchIndex,
    search_index_disponiveis: PackageSearchIndex,
    indice_rx: Option<Receiver<PackageSearchIndex>>,
    provides_rx: Option<Receiver<(String, HashMap<String, String>)>>,
    provides_pendente: Option<(String, Instant)>,
    provides_query: String,
    provides_hits: HashMap<String, String>,
    bin_hits_rx: Option<Receiver<(String, HashMap<String, String>)>>,
    bin_hits_pendente: Option<(String, Instant)>,
    bin_hits_query: String,
    bin_hits: HashMap<String, String>,

    detalhes_modal: Option<PackageDetails>,
    manual_modal: Option<ManualModalState>,
    mostrar_manifesto: bool,
    filtro_manifesto: FiltroManifesto,
    filtro_manifesto_texto: String,
    confirmar_remocao: Option<ConfirmacaoRemocao>,
    mostrar_prefs: bool,
    tarefa_em_curso: Option<TarefaEmCurso>,
    erro_atual: Option<String>,
    aviso_estado: Option<String>,
    largura_acoes_topo: f32,
}

impl PkGuiApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        repo: RepositorioManifestos,
        modo_tema: Option<ModoTema>,
        dry_run: bool,
        elevacao: ElevacaoPrivilegios,
    ) -> Self {
        let loaded = load_settings();
        i18n::set_locale(loaded.lang);

        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        registrar_fontes_cjk(&mut fonts);
        cc.egui_ctx.set_fonts(fonts);

        let mut prefs = PreferenciasApp::new("PkGUI FreeBSD");
        prefs.modo_tema = modo_tema.unwrap_or(loaded.modo_tema);
        prefs.raio_widget_override = Some(8);
        aplicar_estilo_universal(&cc.egui_ctx, &prefs);

        let manifestos = if dry_run {
            repo.carregar_todos_somente_leitura()
        } else {
            repo.carregar_todos()
        }
        .unwrap_or_default();
        let mut pacotes = list_installed_packages().unwrap_or_default();
        ordenar_instalados_mais_recentes(&mut pacotes, &manifestos);
        let installed_names: HashSet<String> = pacotes.iter().map(|p| p.name.clone()).collect();
        let automatic_map: HashMap<String, bool> =
            pacotes.iter().map(|p| (p.name.clone(), p.automatic)).collect();

        let (tx_idx, rx_idx) = mpsc::channel();
        let ctx_idx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let idx = build_installed_search_index();
            let _ = tx_idx.send(idx);
            ctx_idx.request_repaint();
        });

        Self {
            prefs,
            lang: loaded.lang,
            vista: Vista::Instalados,
            repo,
            elevacao,
            dry_run,
            pesquisa: String::new(),
            pacotes,
            installed_names,
            automatic_map,
            available_cache: None,
            manifestos,
            selecionado: None,
            search_index_instalados: PackageSearchIndex::default(),
            search_index_disponiveis: PackageSearchIndex::default(),
            indice_rx: Some(rx_idx),
            provides_rx: None,
            provides_pendente: None,
            provides_query: String::new(),
            provides_hits: HashMap::new(),
            bin_hits_rx: None,
            bin_hits_pendente: None,
            bin_hits_query: String::new(),
            bin_hits: HashMap::new(),
            detalhes_modal: None,
            manual_modal: None,
            mostrar_manifesto: false,
            filtro_manifesto: FiltroManifesto::Todos,
            filtro_manifesto_texto: String::new(),
            confirmar_remocao: None,
            mostrar_prefs: false,
            tarefa_em_curso: None,
            erro_atual: None,
            aviso_estado: None,
            largura_acoes_topo: 390.0,
        }
    }

    fn iniciar_indexacao_instalados(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let idx = build_installed_search_index();
            let _ = tx.send(idx);
            ctx_clone.request_repaint();
        });
        self.indice_rx = Some(rx);
    }

    fn processar_indices_em_segundo_plano(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.indice_rx {
            if let Ok(idx) = rx.try_recv() {
                self.search_index_instalados = idx;
                self.indice_rx = None;
            }
        }
        if let Some(rx) = &self.provides_rx {
            if let Ok((q, hits)) = rx.try_recv() {
                self.provides_query = q;
                self.provides_hits = hits;
                self.provides_rx = None;
            }
        }
        if let Some((q_pend, desde)) = self.provides_pendente.clone() {
            if desde.elapsed() >= Duration::from_millis(280) {
                self.provides_pendente = None;
                let (tx, rx) = mpsc::channel();
                let ctx_clone = ctx.clone();
                std::thread::spawn(move || {
                    let hits = search_provides_packages(&q_pend);
                    let _ = tx.send((q_pend, hits));
                    ctx_clone.request_repaint();
                });
                self.provides_rx = Some(rx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        if let Some(rx) = &self.bin_hits_rx {
            if let Ok((q, hits)) = rx.try_recv() {
                self.bin_hits_query = q;
                self.bin_hits = hits;
                self.bin_hits_rx = None;
            }
        }
        if let Some((q_pend, desde)) = self.bin_hits_pendente.clone() {
            if desde.elapsed() >= Duration::from_millis(180) {
                self.bin_hits_pendente = None;
                let (tx, rx) = mpsc::channel();
                let ctx_clone = ctx.clone();
                std::thread::spawn(move || {
                    let hits = search_installed_binaries(&q_pend);
                    let _ = tx.send((q_pend, hits));
                    ctx_clone.request_repaint();
                });
                self.bin_hits_rx = Some(rx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    fn esta_ocupado(&self) -> bool {
        self.tarefa_em_curso.is_some()
    }

    fn iniciar_tarefa<F>(&mut self, ctx: &egui::Context, titulo: String, detalhe: String, work: F)
    where
        F: FnOnce() -> ResultadoTarefa + Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let res = work();
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
        self.tarefa_em_curso = Some(TarefaEmCurso {
            titulo,
            detalhe,
            inicio: Instant::now(),
            rx,
        });
    }

    fn processar_tarefa_pendente(&mut self, ctx: &egui::Context) {
        let Some(tarefa) = &self.tarefa_em_curso else {
            return;
        };
        let Ok(resultado) = tarefa.rx.try_recv() else {
            return;
        };
        self.tarefa_em_curso = None;

        match resultado {
            ResultadoTarefa::OperacaoConcluida {
                aviso,
                erro,
                manifestos,
                instalados,
                installed_names,
                limpar_cache_disponiveis,
                fechar_detalhes,
                recarregar_vista,
                atualizar_auto_detalhe,
            } => {
                if let Some(m) = manifestos {
                    self.manifestos = m;
                }
                if let Some(names) = installed_names {
                    self.installed_names = names;
                }
                if let Some(mut pkgs) = instalados {
                    ordenar_instalados_mais_recentes(&mut pkgs, &self.manifestos);
                    self.automatic_map =
                        pkgs.iter().map(|p| (p.name.clone(), p.automatic)).collect();
                    if self.vista == Vista::Instalados {
                        self.pacotes = pkgs;
                    }
                }
                if let Some((nome, auto)) = atualizar_auto_detalhe {
                    self.automatic_map.insert(nome.clone(), auto);
                    for p in &mut self.pacotes {
                        if p.name == nome {
                            p.automatic = auto;
                        }
                    }
                    if let Some(d) = &mut self.detalhes_modal {
                        if d.name == nome {
                            d.automatic = auto;
                        }
                    }
                }
                if limpar_cache_disponiveis {
                    self.available_cache = None;
                }
                if fechar_detalhes {
                    self.detalhes_modal = None;
                }
                if let Some(a) = aviso {
                    self.aviso_estado = Some(a);
                }
                if let Some(e) = erro {
                    self.erro_atual = Some(e);
                }
                if recarregar_vista {
                    self.recarregar_vista_sincrona(self.vista);
                    self.iniciar_indexacao_instalados(ctx);
                }
            }
            ResultadoTarefa::DisponiveisCarregados { resultado } => match resultado {
                Ok((cat, names, idx)) => {
                    self.available_cache = Some(cat);
                    self.installed_names = names;
                    self.search_index_disponiveis = idx;
                }
                Err(e) => self.erro_atual = Some(e),
            },
        }
    }

    fn selecionar_pacote(&mut self, nome: String) {
        self.selecionado = Some(nome);
        self.erro_atual = None;
    }

    fn abrir_detalhes_pacote(&mut self, nome: String) {
        self.selecionado = Some(nome.clone());
        self.erro_atual = None;
        let instalado = self.installed_names.contains(&nome);
        match package_details(&nome, instalado) {
            Ok(detalhes) => self.detalhes_modal = Some(detalhes),
            Err(e) => self.erro_atual = Some(e.to_string()),
        }
    }

    fn abrir_manual_pacote(&mut self, detalhes: &PackageDetails) {
        if !detalhes.installed {
            return;
        }
        let paginas = extract_package_man_pages(&detalhes.files);
        if let Some(primeira) = paginas.first() {
            match read_man_page_by_path(&primeira.path) {
                Ok(conteudo) => {
                    self.manual_modal = Some(ManualModalState {
                        pacote: detalhes.name.clone(),
                        titulo_atual: primeira.title.clone(),
                        comando_pesquisa: primeira.name.clone(),
                        filtro_texto: String::new(),
                        paginas,
                        pagina_ativa: Some(0),
                        conteudo,
                        erro: None,
                    });
                }
                Err(e) => {
                    self.manual_modal = Some(ManualModalState {
                        pacote: detalhes.name.clone(),
                        titulo_atual: primeira.title.clone(),
                        comando_pesquisa: primeira.name.clone(),
                        filtro_texto: String::new(),
                        paginas,
                        pagina_ativa: Some(0),
                        conteudo: String::new(),
                        erro: Some(e.to_string()),
                    });
                }
            }
        } else {
            // Sem páginas man próprias no pacote: tenta pelo nome do pacote ou deixa pronto para comandos do sistema (ex.: uname, nc)
            match read_local_man_command(&detalhes.name) {
                Ok((titulo, conteudo)) => {
                    self.manual_modal = Some(ManualModalState {
                        pacote: detalhes.name.clone(),
                        paginas,
                        pagina_ativa: None,
                        comando_pesquisa: detalhes.name.clone(),
                        filtro_texto: String::new(),
                        titulo_atual: titulo,
                        conteudo,
                        erro: None,
                    });
                }
                Err(_) => {
                    self.manual_modal = Some(ManualModalState {
                        pacote: detalhes.name.clone(),
                        paginas,
                        pagina_ativa: None,
                        comando_pesquisa: String::new(),
                        filtro_texto: String::new(),
                        titulo_atual: detalhes.name.clone(),
                        conteudo: String::new(),
                        erro: Some(tr("No manual pages found in this package.")),
                    });
                }
            }
        }
    }

    fn recarregar_manifestos(&mut self) {
        self.manifestos = if self.dry_run {
            self.repo.carregar_todos_somente_leitura()
        } else {
            self.repo.carregar_todos()
        }
        .unwrap_or_default();
    }

    fn recarregar_vista_sincrona(&mut self, vista: Vista) {
        match vista {
            Vista::Instalados => match list_installed_packages() {
                Ok(mut p) => {
                    ordenar_instalados_mais_recentes(&mut p, &self.manifestos);
                    self.installed_names = p.iter().map(|x| x.name.clone()).collect();
                    self.automatic_map =
                        p.iter().map(|x| (x.name.clone(), x.automatic)).collect();
                    self.pacotes = p;
                }
                Err(e) => self.erro_atual = Some(e.to_string()),
            },
            Vista::Disponiveis => {
                if let Ok(names) = list_installed_names() {
                    self.installed_names = names;
                }
            }
            Vista::Atualizacoes => {
                if let Ok(names) = list_installed_names() {
                    self.installed_names = names;
                }
                match list_upgrades() {
                    Ok(p) => self.pacotes = p,
                    Err(e) => self.erro_atual = Some(e.to_string()),
                }
            }
            Vista::Orfaos => {
                if let Ok(names) = list_installed_names() {
                    self.installed_names = names;
                }
                match list_orphan_packages() {
                    Ok(p) => self.pacotes = p,
                    Err(e) => self.erro_atual = Some(e.to_string()),
                }
            }
        }
    }

    fn carregar_vista(&mut self, ctx: &egui::Context, vista: Vista) {
        self.vista = vista;
        self.selecionado = None;
        self.erro_atual = None;

        if vista == Vista::Disponiveis && self.available_cache.is_none() {
            self.iniciar_tarefa(
                ctx,
                tr("Loading available packages..."),
                tr("Querying FreeBSD repository catalog..."),
                || match (list_available_packages(), list_installed_names()) {
                    (Ok(cat), Ok(names)) => {
                        let idx = build_available_search_index();
                        ResultadoTarefa::DisponiveisCarregados {
                            resultado: Ok((cat, names, idx)),
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => ResultadoTarefa::DisponiveisCarregados {
                        resultado: Err(e.to_string()),
                    },
                },
            );
            return;
        }

        self.recarregar_vista_sincrona(vista);
    }

    fn registar_manifesto_para_instalado(&mut self, nome: &str) -> Result<(usize, usize), String> {
        let res = registar_manifesto_sync(&self.repo, nome)?;
        self.recarregar_manifestos();
        Ok(res)
    }

    fn executar_instalacao(&mut self, ctx: &egui::Context, nome: &str) {
        if self.esta_ocupado() {
            return;
        }
        self.erro_atual = None;
        let nome_own = nome.to_string();
        let dry_run = self.dry_run;
        let elevacao = self.elevacao;
        let repo = self.repo.clone();

        let titulo = if dry_run {
            tr_fmt("Simulating installation of {name}...", &[("{name}", &nome_own)])
        } else {
            tr_fmt("Installing {name}...", &[("{name}", &nome_own)])
        };
        let detalhe = if dry_run {
            "pkg install -n".to_string()
        } else {
            "pkg install -y + NOVOS/PARTILHADOS".to_string()
        };

        self.iniciar_tarefa(ctx, titulo, detalhe, move || {
            let instalados_antes: HashMap<String, Package> = if dry_run {
                HashMap::new()
            } else {
                list_installed_packages()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| (p.name.clone(), p))
                    .collect()
            };

            match pkg::install_package_with(&nome_own, dry_run, elevacao) {
                Ok(saida) => {
                    if dry_run {
                        let resumo = saida.lines().take(4).collect::<Vec<_>>().join(" · ");
                        let acao = if resumo.is_empty() {
                            format!("pkg install -n {nome_own}")
                        } else {
                            format!("pkg install -n {nome_own}: {resumo}")
                        };
                        return ResultadoTarefa::OperacaoConcluida {
                            aviso: Some(tr_fmt("[Simulation] {action}", &[("{action}", &acao)])),
                            erro: None,
                            manifestos: None,
                            instalados: None,
                            installed_names: None,
                            limpar_cache_disponiveis: false,
                            fechar_detalhes: false,
                            recarregar_vista: false,
                            atualizar_auto_detalhe: None,
                        };
                    }

                    let aviso = match reconciliar_estado_real_pkg(
                        &repo,
                        std::slice::from_ref(&nome_own),
                        &instalados_antes,
                    ) {
                        Ok(lote) => {
                            if let Some(plano) = lote
                                .instalados_ou_atualizados
                                .iter()
                                .find(|p| p.pacote == nome_own)
                            {
                                tr_fmt(
                                    "Manifest registered for {name}: {novos} NOVOS, {part} PARTILHADOS.",
                                    &[
                                        ("{name}", &nome_own),
                                        ("{novos}", &plano.criados_como_novos.len().to_string()),
                                        (
                                            "{part}",
                                            &plano.promovidos_a_partilhados.len().to_string(),
                                        ),
                                    ],
                                )
                            } else {
                                format!("{nome_own} OK")
                            }
                        }
                        Err(err_man) => format!("{nome_own}: {err_man}"),
                    };
                    let manifestos = repo.carregar_todos().ok();
                    let instalados = list_installed_packages().ok();
                    let installed_names = instalados
                        .as_ref()
                        .map(|p| p.iter().map(|x| x.name.clone()).collect());

                    ResultadoTarefa::OperacaoConcluida {
                        aviso: Some(aviso),
                        erro: None,
                        manifestos,
                        instalados,
                        installed_names,
                        limpar_cache_disponiveis: false,
                        fechar_detalhes: true,
                        recarregar_vista: true,
                        atualizar_auto_detalhe: None,
                    }
                }
                Err(e) => ResultadoTarefa::OperacaoConcluida {
                    aviso: None,
                    erro: Some(e.to_string()),
                    manifestos: None,
                    instalados: None,
                    installed_names: None,
                    limpar_cache_disponiveis: false,
                    fechar_detalhes: false,
                    recarregar_vista: false,
                    atualizar_auto_detalhe: None,
                },
            }
        });
    }

    fn executar_reinstalacao(&mut self, ctx: &egui::Context, nome: &str) {
        if self.esta_ocupado() {
            return;
        }
        self.erro_atual = None;
        let nome_own = nome.to_string();
        let dry_run = self.dry_run;
        let elevacao = self.elevacao;
        let repo = self.repo.clone();
        let titulo = if dry_run {
            tr_fmt("Simulating installation of {name}...", &[("{name}", &nome_own)])
        } else {
            tr_fmt("Reinstalling {name}...", &[("{name}", &nome_own)])
        };
        let detalhe = if dry_run {
            format!("pkg install -f -n {nome_own}")
        } else {
            "pkg install -f + NOVOS/PARTILHADOS".to_string()
        };

        self.iniciar_tarefa(ctx, titulo, detalhe, move || {
            let instalados_antes: HashMap<String, Package> = if dry_run {
                HashMap::new()
            } else {
                list_installed_packages()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| (p.name.clone(), p))
                    .collect()
            };

            match reinstall_package_with(&nome_own, dry_run, elevacao) {
                Ok(saida) => {
                    if dry_run {
                        let resumo = saida.lines().take(4).collect::<Vec<_>>().join(" · ");
                        let acao = if resumo.is_empty() {
                            format!("pkg install -f -n {nome_own}")
                        } else {
                            format!("pkg install -f -n {nome_own}: {resumo}")
                        };
                        return ResultadoTarefa::OperacaoConcluida {
                            aviso: Some(tr_fmt("[Simulation] {action}", &[("{action}", &acao)])),
                            erro: None,
                            manifestos: None,
                            instalados: None,
                            installed_names: None,
                            limpar_cache_disponiveis: false,
                            fechar_detalhes: false,
                            recarregar_vista: false,
                            atualizar_auto_detalhe: None,
                        };
                    }

                    let aviso = match reconciliar_estado_real_pkg(
                        &repo,
                        std::slice::from_ref(&nome_own),
                        &instalados_antes,
                    ) {
                        Ok(lote) => {
                            if let Some(plano) = lote
                                .instalados_ou_atualizados
                                .iter()
                                .find(|p| p.pacote == nome_own)
                            {
                                tr_fmt(
                                    "Manifest registered for {name}: {novos} NOVOS, {part} PARTILHADOS.",
                                    &[
                                        ("{name}", &nome_own),
                                        ("{novos}", &plano.criados_como_novos.len().to_string()),
                                        (
                                            "{part}",
                                            &plano.promovidos_a_partilhados.len().to_string(),
                                        ),
                                    ],
                                )
                            } else {
                                format!("{nome_own} OK")
                            }
                        }
                        Err(err_man) => format!("{nome_own}: {err_man}"),
                    };
                    let manifestos = repo.carregar_todos().ok();
                    let instalados = list_installed_packages().ok();
                    let installed_names = instalados
                        .as_ref()
                        .map(|p| p.iter().map(|x| x.name.clone()).collect());
                    ResultadoTarefa::OperacaoConcluida {
                        aviso: Some(aviso),
                        erro: None,
                        manifestos,
                        instalados,
                        installed_names,
                        limpar_cache_disponiveis: false,
                        fechar_detalhes: true,
                        recarregar_vista: true,
                        atualizar_auto_detalhe: None,
                    }
                }
                Err(e) => ResultadoTarefa::OperacaoConcluida {
                    aviso: None,
                    erro: Some(e.to_string()),
                    manifestos: None,
                    instalados: None,
                    installed_names: None,
                    limpar_cache_disponiveis: false,
                    fechar_detalhes: false,
                    recarregar_vista: false,
                    atualizar_auto_detalhe: None,
                },
            }
        });
    }

    fn executar_atualizacao(&mut self, ctx: &egui::Context, nome: &str) {
        if self.esta_ocupado() {
            return;
        }
        self.erro_atual = None;
        let nome_own = nome.to_string();
        let dry_run = self.dry_run;
        let elevacao = self.elevacao;
        let repo = self.repo.clone();
        let titulo = if dry_run {
            tr_fmt("[Simulation] {action}", &[("{action}", &format!("pkg upgrade -n {nome_own}"))])
        } else {
            tr("Upgrading all packages...")
        };
        let detalhe = if dry_run {
            format!("pkg upgrade -n {nome_own}")
        } else {
            format!("pkg upgrade -y {nome_own} + NOVOS/PARTILHADOS")
        };

        self.iniciar_tarefa(ctx, titulo, detalhe, move || {
            let instalados_antes: HashMap<String, Package> = if dry_run {
                HashMap::new()
            } else {
                list_installed_packages()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| (p.name.clone(), p))
                    .collect()
            };

            match upgrade_package_with(&nome_own, dry_run, elevacao) {
                Ok(saida) => {
                    if dry_run {
                        let resumo = saida.lines().take(4).collect::<Vec<_>>().join(" · ");
                        let acao = if resumo.is_empty() {
                            format!("pkg upgrade -n {nome_own}")
                        } else {
                            format!("pkg upgrade -n {nome_own}: {resumo}")
                        };
                        return ResultadoTarefa::OperacaoConcluida {
                            aviso: Some(tr_fmt("[Simulation] {action}", &[("{action}", &acao)])),
                            erro: None,
                            manifestos: None,
                            instalados: None,
                            installed_names: None,
                            limpar_cache_disponiveis: false,
                            fechar_detalhes: false,
                            recarregar_vista: false,
                            atualizar_auto_detalhe: None,
                        };
                    }

                    let aviso = match reconciliar_estado_real_pkg(
                        &repo,
                        std::slice::from_ref(&nome_own),
                        &instalados_antes,
                    ) {
                        Ok(lote) => {
                            if let Some(plano) = lote
                                .instalados_ou_atualizados
                                .iter()
                                .find(|p| p.pacote == nome_own)
                            {
                                tr_fmt(
                                    "Manifest registered for {name}: {novos} NOVOS, {part} PARTILHADOS.",
                                    &[
                                        ("{name}", &nome_own),
                                        ("{novos}", &plano.criados_como_novos.len().to_string()),
                                        (
                                            "{part}",
                                            &plano.promovidos_a_partilhados.len().to_string(),
                                        ),
                                    ],
                                )
                            } else {
                                tr("Packages upgraded successfully.")
                            }
                        }
                        Err(err_man) => format!("{nome_own}: {err_man}"),
                    };
                    let manifestos = repo.carregar_todos().ok();
                    let instalados = list_installed_packages().ok();
                    let installed_names = instalados
                        .as_ref()
                        .map(|p| p.iter().map(|x| x.name.clone()).collect());
                    ResultadoTarefa::OperacaoConcluida {
                        aviso: Some(aviso),
                        erro: None,
                        manifestos,
                        instalados,
                        installed_names,
                        limpar_cache_disponiveis: true,
                        fechar_detalhes: true,
                        recarregar_vista: true,
                        atualizar_auto_detalhe: None,
                    }
                }
                Err(e) => ResultadoTarefa::OperacaoConcluida {
                    aviso: None,
                    erro: Some(e.to_string()),
                    manifestos: None,
                    instalados: None,
                    installed_names: None,
                    limpar_cache_disponiveis: false,
                    fechar_detalhes: false,
                    recarregar_vista: false,
                    atualizar_auto_detalhe: None,
                },
            }
        });
    }

    fn executar_alterar_automatico(&mut self, ctx: &egui::Context, nome: &str, automatico: bool) {
        if self.esta_ocupado() {
            return;
        }
        self.erro_atual = None;
        let nome_own = nome.to_string();
        let dry_run = self.dry_run;
        let elevacao = self.elevacao;
        let flag = if automatico { "1" } else { "0" };
        let titulo = if automatico {
            tr("Mark Auto")
        } else {
            tr("Mark Manual")
        };

        self.iniciar_tarefa(
            ctx,
            format!("{titulo}: {nome_own}"),
            format!("pkg set -y -A {flag} {nome_own}"),
            move || match set_package_automatic_with(&nome_own, automatico, dry_run, elevacao) {
                Ok(out) => {
                    if dry_run {
                        return ResultadoTarefa::OperacaoConcluida {
                            aviso: Some(tr_fmt("[Simulation] {action}", &[("{action}", &out)])),
                            erro: None,
                            manifestos: None,
                            instalados: None,
                            installed_names: None,
                            limpar_cache_disponiveis: false,
                            fechar_detalhes: false,
                            recarregar_vista: false,
                            atualizar_auto_detalhe: None,
                        };
                    }
                    let msg = if automatico {
                        tr_fmt(
                            "{name} marked as Automatic (automatic=1).",
                            &[("{name}", &nome_own)],
                        )
                    } else {
                        tr_fmt(
                            "{name} marked as Manual (automatic=0).",
                            &[("{name}", &nome_own)],
                        )
                    };
                    let instalados = list_installed_packages().ok();
                    let installed_names = instalados
                        .as_ref()
                        .map(|p| p.iter().map(|x| x.name.clone()).collect());
                    ResultadoTarefa::OperacaoConcluida {
                        aviso: Some(msg),
                        erro: None,
                        manifestos: None,
                        instalados,
                        installed_names,
                        limpar_cache_disponiveis: false,
                        fechar_detalhes: false,
                        recarregar_vista: true,
                        atualizar_auto_detalhe: Some((nome_own, automatico)),
                    }
                }
                Err(e) => ResultadoTarefa::OperacaoConcluida {
                    aviso: None,
                    erro: Some(e.to_string()),
                    manifestos: None,
                    instalados: None,
                    installed_names: None,
                    limpar_cache_disponiveis: false,
                    fechar_detalhes: false,
                    recarregar_vista: false,
                    atualizar_auto_detalhe: None,
                },
            },
        );
    }

    fn preparar_remocao(&mut self, nome: &str) {
        self.erro_atual = None;
        if is_critical_package(nome) {
            self.erro_atual = Some(tr_fmt(
                "{name} is essential for the system and cannot be removed.",
                &[("{name}", nome)],
            ));
            return;
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let padroes = self
            .manifestos
            .get(nome)
            .map(|m| m.home_configs.clone())
            .unwrap_or_default();
        let encontrados = home
            .as_deref()
            .map(|h| inspecionar_home_configs(h, &padroes))
            .unwrap_or_default();

        let plano = self.repo.processar_remocao(nome, encontrados, false).ok();
        let cascata = collect_cascade_removal_impact(nome).unwrap_or_default();
        self.confirmar_remocao = Some(ConfirmacaoRemocao {
            pacote: nome.to_string(),
            plano,
            cascata,
            confirmado_cascata: false,
        });
    }

    fn confirmar_e_remover(&mut self, ctx: &egui::Context, conf: ConfirmacaoRemocao) {
        if self.esta_ocupado() {
            return;
        }
        let nome = conf.pacote;
        let dry_run = self.dry_run;
        let elevacao = self.elevacao;
        let repo = self.repo.clone();

        let titulo = if dry_run {
            tr_fmt("Simulating removal of {name}...", &[("{name}", &nome)])
        } else {
            tr_fmt("Removing {name}...", &[("{name}", &nome)])
        };
        let detalhe = if dry_run {
            format!("pkg delete -n {nome}")
        } else {
            "pkg delete + NOVOS/PARTILHADOS ($HOME)".to_string()
        };

        self.iniciar_tarefa(ctx, titulo, detalhe, move || {
            let instalados_antes: HashMap<String, Package> = if dry_run {
                HashMap::new()
            } else {
                list_installed_packages()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| (p.name.clone(), p))
                    .collect()
            };

            match pkg::remove_package_with(&nome, dry_run, elevacao) {
                Ok(saida) => {
                    if dry_run {
                        let resumo = saida.lines().take(4).collect::<Vec<_>>().join(" · ");
                        let acao = if resumo.is_empty() {
                            format!("pkg delete -n {nome}")
                        } else {
                            format!("pkg delete -n {nome}: {resumo}")
                        };
                        ResultadoTarefa::OperacaoConcluida {
                            aviso: Some(tr_fmt("[Simulation] {action}", &[("{action}", &acao)])),
                            erro: None,
                            manifestos: None,
                            instalados: None,
                            installed_names: None,
                            limpar_cache_disponiveis: false,
                            fechar_detalhes: false,
                            recarregar_vista: false,
                            atualizar_auto_detalhe: None,
                        }
                    } else {
                        let erro_reconc =
                            reconciliar_estado_real_pkg(&repo, &[], &instalados_antes).err();
                        let manifestos = repo.carregar_todos().ok();
                        let instalados = list_installed_packages().ok();
                        let installed_names = instalados
                            .as_ref()
                            .map(|p| p.iter().map(|x| x.name.clone()).collect());
                        ResultadoTarefa::OperacaoConcluida {
                            aviso: Some(tr_fmt("{name} removed.", &[("{name}", &nome)])),
                            erro: erro_reconc,
                            manifestos,
                            instalados,
                            installed_names,
                            limpar_cache_disponiveis: false,
                            fechar_detalhes: true,
                            recarregar_vista: true,
                            atualizar_auto_detalhe: None,
                        }
                    }
                }
                Err(e) => ResultadoTarefa::OperacaoConcluida {
                    aviso: None,
                    erro: Some(e.to_string()),
                    manifestos: None,
                    instalados: None,
                    installed_names: None,
                    limpar_cache_disponiveis: false,
                    fechar_detalhes: false,
                    recarregar_vista: false,
                    atualizar_auto_detalhe: None,
                },
            }
        });
    }
}

impl eframe::App for PkGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if debug_keys_enabled() {
            let focus_id = ctx.memory(|m| m.focused());
            ctx.input(|i| {
                for ev in &i.events {
                    if matches!(ev, egui::Event::Key { .. } | egui::Event::Ime(_)) {
                        eprintln!("[pkgui-keys] focus={focus_id:?} ev={ev:?}");
                    }
                }
            });
        }
        self.processar_tarefa_pendente(ctx);
        self.processar_indices_em_segundo_plano(ctx);
        aplicar_estilo_universal(ctx, &self.prefs);
        let tema: Tema = self.prefs.resolver_tema();
        let ocupado = self.esta_ocupado();

        if ocupado {
            ctx.set_cursor_icon(egui::CursorIcon::Wait);
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // ====================================================================
        // 1. TOP BAR ESTILO PkGUI (Pesquisa à esquerda + Ações alinhadas à direita)
        // ====================================================================
        egui::TopBottomPanel::top("header_bar")
            .frame(
                egui::Frame::NONE
                    .fill(tema.barra_titulo.para_color32())
                    .stroke(Stroke::new(1.0_f32, tema.separador.para_color32()))
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                if ocupado {
                    ui.disable();
                }
                let largura_total = ui.available_width();
                let cabe_numa_linha = largura_total >= self.largura_acoes_topo + 230.0;

                if cabe_numa_linha {
                    let largura_pesquisa =
                        (largura_total - self.largura_acoes_topo - 24.0).max(200.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        self.render_caixa_pesquisa(ui, &tema, largura_pesquisa);
                        let sobra = (ui.available_width() - self.largura_acoes_topo - 12.0).max(0.0);
                        if sobra > 1.0 {
                            ui.add_space(sobra);
                        }
                        let w = self.render_acoes_topo(ui, ctx, &tema);
                        self.largura_acoes_topo = w;
                    });
                } else {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        self.render_caixa_pesquisa(ui, &tema, largura_total);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let sobra = (ui.available_width() - self.largura_acoes_topo).max(0.0);
                            if sobra > 1.0 {
                                ui.add_space(sobra);
                            }
                            let w = self.render_acoes_topo(ui, ctx, &tema);
                            self.largura_acoes_topo = w;
                        });
                    });
                }
            });

        // ====================================================================
        // 2. BARRA LATERAL ESQUERDA COM BOTÕES EM BLOCOS (igual ao PkGUI)
        // ====================================================================
        let fundo_sidebar = tema.fundo_janela.misturar(tema.barra_titulo, 0.35);
        egui::SidePanel::left("sidebar_blocos")
            .exact_width(220.0)
            .frame(
                egui::Frame::NONE
                    .fill(fundo_sidebar.para_color32())
                    .stroke(Stroke::new(1.0_f32, tema.separador.para_color32()))
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                if ocupado {
                    ui.disable();
                }
                let largura_btn = ui.available_width();

                // BLOCO 1: Vistas de pacotes
                for (icone, rotulo, vista) in [
                    (icons::PACKAGE, tr("Installed"), Vista::Instalados),
                    (icons::GLOBE, tr("Available"), Vista::Disponiveis),
                    (icons::ARROW_CIRCLE_UP, tr("Updates"), Vista::Atualizacoes),
                    (icons::BROOM, tr("Orphans"), Vista::Orfaos),
                ] {
                    let ativo = self.vista == vista;
                    let fill = if ativo {
                        tema.destaque.para_color32_alfa(38)
                    } else {
                        tema.fundo_cartao.para_color32()
                    };
                    let stroke = if ativo {
                        Stroke::new(1.0_f32, tema.destaque.para_color32())
                    } else {
                        Stroke::new(1.0_f32, tema.borda.para_color32())
                    };
                    let fg = if ativo {
                        tema.destaque.para_color32()
                    } else {
                        tema.texto_principal.para_color32()
                    };
                    let btn = egui::Button::new(
                        RichText::new(icone_txt(icone, &rotulo)).size(13.0).color(fg),
                    )
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(egui::vec2(largura_btn, 34.0));
                    if ui.add(btn).clicked() {
                        self.carregar_vista(ctx, vista);
                    }
                    ui.add_space(4.0);
                }

                ui.add_space(6.0);
                linha_separadora(ui, &tema);
                ui.add_space(10.0);

                // BLOCO 2: Ações adaptativas + Automatização + Manifesto
                let sel = self.selecionado.clone();
                let sel_instalado = sel
                    .as_deref()
                    .is_some_and(|n| self.installed_names.contains(n));
                let sel_critico = sel.as_deref().is_some_and(is_critical_package);
                let sel_auto = sel
                    .as_deref()
                    .is_some_and(|n| self.automatic_map.get(n).copied().unwrap_or(false));

                let pode_instalar = sel.is_some() && !sel_instalado;
                let pode_remover = sel.is_some() && sel_instalado && !sel_critico;
                let pode_reinstalar = sel.is_some() && sel_instalado;

                if self.vista == Vista::Atualizacoes {
                    let rotulo_upd = if self.dry_run {
                        tr("Simulate Update")
                    } else {
                        tr("Update")
                    };
                    if ui
                        .add_enabled(
                            sel_instalado,
                            sidebar_btn(
                                &tema,
                                &icone_txt(icons::ARROW_CIRCLE_UP, &rotulo_upd),
                                largura_btn,
                                false,
                            ),
                        )
                        .clicked()
                    {
                        if let Some(nome) = sel.as_deref() {
                            self.executar_atualizacao(ctx, nome);
                        }
                    }
                } else if ui
                    .add_enabled(
                        pode_instalar,
                        sidebar_btn(
                            &tema,
                            &icone_txt(icons::DOWNLOAD_SIMPLE, &tr("Install")),
                            largura_btn,
                            false,
                        ),
                    )
                    .clicked()
                {
                    if let Some(nome) = sel.as_deref() {
                        self.executar_instalacao(ctx, nome);
                    }
                }
                ui.add_space(4.0);

                if ui
                    .add_enabled(
                        pode_remover,
                        sidebar_btn(
                            &tema,
                            &icone_txt(icons::TRASH, &tr("Remove")),
                            largura_btn,
                            false,
                        ),
                    )
                    .clicked()
                {
                    if let Some(nome) = sel.as_deref() {
                        self.preparar_remocao(nome);
                    }
                }
                ui.add_space(4.0);

                if ui
                    .add_enabled(
                        pode_reinstalar,
                        sidebar_btn(
                            &tema,
                            &icone_txt(icons::ARROWS_CLOCKWISE, &tr("Reinstall")),
                            largura_btn,
                            false,
                        ),
                    )
                    .clicked()
                {
                    if let Some(nome) = sel.as_deref() {
                        self.executar_reinstalacao(ctx, nome);
                    }
                }
                ui.add_space(4.0);

                let (auto_icone, auto_rotulo) = if sel_auto {
                    (icons::SHIELD_CHECK, tr("Mark Manual"))
                } else {
                    (icons::GEAR, tr("Mark Auto"))
                };
                if ui
                    .add_enabled(
                        sel_instalado,
                        sidebar_btn(
                            &tema,
                            &icone_txt(auto_icone, &auto_rotulo),
                            largura_btn,
                            false,
                        ),
                    )
                    .clicked()
                {
                    if let Some(nome) = sel.as_deref() {
                        self.executar_alterar_automatico(ctx, nome, !sel_auto);
                    }
                }
                ui.add_space(4.0);

                // Botão "Manifesto" que abre janela modal com a listagem
                if ui
                    .add(sidebar_btn(
                        &tema,
                        &icone_txt(icons::FILE_TEXT, &tr("Manifest")),
                        largura_btn,
                        self.mostrar_manifesto,
                    ))
                    .clicked()
                {
                    self.recarregar_manifestos();
                    self.mostrar_manifesto = true;
                }

                ui.add_space(10.0);
                linha_separadora(ui, &tema);
                ui.add_space(10.0);

                // BLOCO 3: Sistema (Preferências / Sair)
                if ui
                    .add(sidebar_btn(
                        &tema,
                        &icone_txt(icons::GEAR, &tr("Preferences")),
                        largura_btn,
                        self.mostrar_prefs,
                    ))
                    .clicked()
                {
                    i18n::refresh_po_catalogs();
                    self.mostrar_prefs = true;
                }
                ui.add_space(4.0);

                if ui
                    .add(sidebar_btn(
                        &tema,
                        &icone_txt(icons::SIGN_OUT, &tr("Quit")),
                        largura_btn,
                        false,
                    ))
                    .clicked()
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });

        // ====================================================================
        // 3. TELA CENTRAL: LISTAGEM DE PACOTES (clicar abre janela de detalhes)
        // ====================================================================
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(tema.fundo_janela.para_color32())
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                if ocupado {
                    ui.disable();
                }

                if let Some(err) = self.erro_atual.clone() {
                    cartao_frame(&tema).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.colored_label(tema.perigo.para_color32(), &err);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if botao_neutro(ui, &tema, "×").clicked() {
                                    self.erro_atual = None;
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                }
                if let Some(msg) = self.aviso_estado.clone() {
                    cartao_frame(&tema).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.colored_label(tema.sucesso.para_color32(), &msg);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if botao_neutro(ui, &tema, "×").clicked() {
                                    self.aviso_estado = None;
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                }

                let q = self.pesquisa.trim().to_lowercase();

                if self.vista == Vista::Disponiveis && q.len() >= 2 {
                    if q != self.provides_query
                        && self.provides_rx.is_none()
                        && self
                            .provides_pendente
                            .as_ref()
                            .map_or(true, |(s, _)| s != &q)
                    {
                        self.provides_pendente = Some((q.clone(), Instant::now()));
                    }
                } else if q.len() < 2 {
                    self.provides_pendente = None;
                }

                if q.len() >= 2 {
                    if q != self.bin_hits_query
                        && self.bin_hits_rx.is_none()
                        && self
                            .bin_hits_pendente
                            .as_ref()
                            .map_or(true, |(s, _)| s != &q)
                    {
                        self.bin_hits_pendente = Some((q.clone(), Instant::now()));
                    }
                } else {
                    self.bin_hits_pendente = None;
                }

                let base_pkgs: &[Package] = if self.vista == Vista::Disponiveis {
                    self.available_cache.as_deref().unwrap_or(&[])
                } else {
                    &self.pacotes
                };

                let mut diretos: Vec<(Package, Option<String>)> = Vec::new();
                let mut indiretos: Vec<(Package, Option<String>)> = Vec::new();

                for p in base_pkgs {
                    if q.is_empty() {
                        diretos.push((p.clone(), None));
                        if self.vista == Vista::Disponiveis && diretos.len() >= 200 {
                            break;
                        }
                        continue;
                    }

                    let match_direto = p.name.to_lowercase().contains(&q)
                        || p.comment.to_lowercase().contains(&q)
                        || p.origin.to_lowercase().contains(&q);
                    if match_direto {
                        diretos.push((p.clone(), None));
                        continue;
                    }

                    if q.len() >= 2 {
                        let hint = if self.vista == Vista::Disponiveis {
                            self.search_index_disponiveis
                                .match_hint(&p.name, &q)
                                .or_else(|| self.search_index_instalados.match_hint(&p.name, &q))
                                .or_else(|| {
                                    (q == self.provides_query)
                                        .then(|| self.provides_hits.get(&p.name))
                                        .flatten()
                                        .map(|path| format!("[bin/prov: {path}]"))
                                })
                                .or_else(|| {
                                    (q == self.bin_hits_query)
                                        .then(|| self.bin_hits.get(&p.name))
                                        .flatten()
                                        .map(|path| format!("[bin: {path}]"))
                                })
                        } else {
                            self.search_index_instalados
                                .match_hint(&p.name, &q)
                                .or_else(|| {
                                    (q == self.bin_hits_query)
                                        .then(|| self.bin_hits.get(&p.name))
                                        .flatten()
                                        .map(|path| format!("[bin: {path}]"))
                                })
                        };

                        if let Some(h) = hint {
                            indiretos.push((p.clone(), Some(h)));
                        }
                    }
                }

                let mut lista = diretos;
                lista.extend(indiretos);
                if self.vista == Vista::Disponiveis && lista.len() > 200 {
                    lista.truncate(200);
                }

                // Cabeçalho da lista central
                ui.horizontal(|ui| {
                    let titulo_lista = if q.is_empty() {
                        format!("{} ({})", self.vista.titulo(), lista.len())
                    } else {
                        format!("{} ({})", tr("Search Results"), lista.len())
                    };
                    ui.label(RichText::new(titulo_lista).size(18.0).strong());

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.vista == Vista::Orfaos && !self.pacotes.is_empty() {
                            if botao_perigo(
                                ui,
                                &tema,
                                &icone_txt(icons::TRASH, &tr("Remove All Orphans")),
                            )
                            .clicked()
                            {
                                let nomes: Vec<String> =
                                    self.pacotes.iter().map(|p| p.name.clone()).collect();
                                let repo = self.repo.clone();
                                let dry_run = self.dry_run;
                                let elevacao = self.elevacao;
                                let titulo = if dry_run {
                                    tr_fmt(
                                        "Simulating removal of {name}...",
                                        &[("{name}", &tr("Orphans"))],
                                    )
                                } else {
                                    tr("Removing orphan packages...")
                                };
                                let detalhe = format!(
                                    "pkg delete {} ({})",
                                    if dry_run { "-n" } else { "-y" },
                                    nomes.len()
                                );
                                self.iniciar_tarefa(ctx, titulo, detalhe, move || {
                                    let instalados_antes: HashMap<String, Package> = if dry_run {
                                        HashMap::new()
                                    } else {
                                        list_installed_packages()
                                            .unwrap_or_default()
                                            .into_iter()
                                            .map(|p| (p.name.clone(), p))
                                            .collect()
                                    };
                                    match remove_packages_with(&nomes, dry_run, elevacao) {
                                        Ok(saida) => {
                                            if dry_run {
                                                let resumo = saida
                                                    .lines()
                                                    .take(4)
                                                    .collect::<Vec<_>>()
                                                    .join(" · ");
                                                let acao = if resumo.is_empty() {
                                                    "pkg delete -n <orphans>".to_string()
                                                } else {
                                                    format!("pkg delete -n <orphans>: {resumo}")
                                                };
                                                return ResultadoTarefa::OperacaoConcluida {
                                                    aviso: Some(tr_fmt(
                                                        "[Simulation] {action}",
                                                        &[("{action}", &acao)],
                                                    )),
                                                    erro: None,
                                                    manifestos: None,
                                                    instalados: None,
                                                    installed_names: None,
                                                    limpar_cache_disponiveis: false,
                                                    fechar_detalhes: false,
                                                    recarregar_vista: false,
                                                    atualizar_auto_detalhe: None,
                                                };
                                            }
                                            let erro_reconc = reconciliar_estado_real_pkg(
                                                &repo,
                                                &[],
                                                &instalados_antes,
                                            )
                                            .err();
                                            let manifestos = repo.carregar_todos().ok();
                                            let instalados = list_installed_packages().ok();
                                            let installed_names = instalados.as_ref().map(|p| {
                                                p.iter().map(|x| x.name.clone()).collect()
                                            });
                                            ResultadoTarefa::OperacaoConcluida {
                                                aviso: Some(tr("Orphan packages removed.")),
                                                erro: erro_reconc,
                                                manifestos,
                                                instalados,
                                                installed_names,
                                                limpar_cache_disponiveis: false,
                                                fechar_detalhes: false,
                                                recarregar_vista: true,
                                                atualizar_auto_detalhe: None,
                                            }
                                        }
                                        Err(e) => ResultadoTarefa::OperacaoConcluida {
                                            aviso: None,
                                            erro: Some(e.to_string()),
                                            manifestos: None,
                                            instalados: None,
                                            installed_names: None,
                                            limpar_cache_disponiveis: false,
                                            fechar_detalhes: false,
                                            recarregar_vista: false,
                                            atualizar_auto_detalhe: None,
                                        },
                                    }
                                });
                            }
                        } else {
                            let hint = if self.vista == Vista::Disponiveis && q.is_empty() {
                                tr("1 click: select · Double click: details · first 200")
                            } else {
                                tr("1 click: select · Double click: open details")
                            };
                            ui.label(
                                RichText::new(hint)
                                    .size(11.5)
                                    .color(tema.texto_secundario.para_color32()),
                            );
                        }
                    });
                });
                ui.add_space(10.0);

                // Tabela central em 2 colunas alinhadas (Nome | Descrição com word-wrap)
                let tabela_frame = egui::Frame::NONE
                    .fill(tema.fundo_cartao.para_color32())
                    .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                    .corner_radius(CornerRadius::same(tema.raio_janela))
                    .inner_margin(Margin::same(1));

                let mut mudar_para_disponiveis = false;
                tabela_frame.show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(ui.available_height());
                    ui.spacing_mut().item_spacing.y = 0.0;

                    let largura_nome = (ui.available_width() * 0.28).clamp(185.0, 260.0);
                    let largura_desc = (ui.available_width() - largura_nome - 44.0).max(180.0);

                    // Cabeçalho das 2 colunas alinhadas
                    egui::Frame::NONE
                        .fill(fundo_sidebar.para_color32())
                        .corner_radius(CornerRadius {
                            nw: tema.raio_janela,
                            ne: tema.raio_janela,
                            sw: 0,
                            se: 0,
                        })
                        .inner_margin(Margin::symmetric(12, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(largura_nome, 18.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.set_min_width(largura_nome);
                                        ui.set_max_width(largura_nome);
                                        ui.label(
                                            RichText::new(tr("Name"))
                                                .strong()
                                                .size(12.0)
                                                .color(tema.texto_secundario.para_color32()),
                                        );
                                    },
                                );
                                ui.add_space(12.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(largura_desc, 18.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.set_min_width(largura_desc);
                                        ui.label(
                                            RichText::new(tr("Description"))
                                                .strong()
                                                .size(12.0)
                                                .color(tema.texto_secundario.para_color32()),
                                        );
                                    },
                                );
                            });
                        });

                    linha_separadora(ui, &tema);

                    if lista.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(48.0);
                            ui.label(
                                RichText::new(tr("No packages found."))
                                    .size(14.0)
                                    .color(tema.texto_secundario.para_color32()),
                            );
                            if !q.is_empty() && self.vista != Vista::Disponiveis {
                                ui.add_space(12.0);
                                if botao_neutro(
                                    ui,
                                    &tema,
                                    &icone_txt(
                                        icons::MAGNIFYING_GLASS,
                                        &tr("Search in Available"),
                                    ),
                                )
                                .clicked()
                                {
                                    mudar_para_disponiveis = true;
                                }
                            }
                        });
                        return;
                    }

                    egui::ScrollArea::vertical()
                        .id_salt(("lista_central", self.vista as u8))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;

                            for (idx, (pkg, match_hint)) in lista.iter().enumerate() {
                                if idx > 0 {
                                    linha_separadora(ui, &tema);
                                }
                                let selecionado =
                                    self.selecionado.as_deref() == Some(pkg.name.as_str());
                                let row_id = ui.make_persistent_id(("central_pkg_row", &pkg.name));
                                let hovered = ui
                                    .ctx()
                                    .read_response(row_id)
                                    .is_some_and(|r| r.hovered());

                                let fill = if selecionado {
                                    tema.destaque.para_color32_alfa(28)
                                } else if hovered {
                                    tema.fundo_janela.para_color32()
                                } else {
                                    egui::Color32::TRANSPARENT
                                };

                                let tem_manifesto = self.manifestos.contains_key(&pkg.name);
                                let esta_instalado = self.installed_names.contains(&pkg.name);
                                let eh_auto = esta_instalado
                                    && (pkg.automatic
                                        || self
                                            .automatic_map
                                            .get(&pkg.name)
                                            .copied()
                                            .unwrap_or(false));

                                let frame_resp = egui::Frame::NONE
                                    .fill(fill)
                                    .inner_margin(Margin::symmetric(12, 5))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.horizontal(|ui| {
                                            // Coluna 1: Nome (largura fixa forçada para alinhamento exato)
                                            let tem_badge = tem_manifesto
                                                || eh_auto
                                                || (self.vista == Vista::Disponiveis
                                                    && esta_instalado)
                                                || self.vista == Vista::Atualizacoes
                                                || self.vista == Vista::Orfaos;
                                            let max_nome_w = if tem_badge {
                                                (largura_nome - 68.0).max(105.0)
                                            } else {
                                                largura_nome
                                            };
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(largura_nome, 18.0),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    ui.set_min_width(largura_nome);
                                                    ui.set_max_width(largura_nome);
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(max_nome_w, 18.0),
                                                        Layout::left_to_right(Align::Center),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(&pkg.name)
                                                                        .strong()
                                                                        .size(13.0)
                                                                        .color(if selecionado {
                                                                            tema.destaque
                                                                                .para_color32()
                                                                        } else {
                                                                            tema.texto_principal
                                                                                .para_color32()
                                                                        }),
                                                                )
                                                                .truncate(),
                                                            );
                                                        },
                                                    );
                                                    if tem_manifesto {
                                                        badge_chip(
                                                            ui,
                                                            "M",
                                                            tema.destaque.para_color32_alfa(30),
                                                            tema.destaque.para_color32(),
                                                        );
                                                    }
                                                    if eh_auto && self.vista != Vista::Orfaos {
                                                        badge_chip(
                                                            ui,
                                                            &tr("Auto"),
                                                            tema.aviso.para_color32_alfa(30),
                                                            tema.aviso.para_color32(),
                                                        );
                                                    }
                                                    if self.vista == Vista::Disponiveis
                                                        && esta_instalado
                                                    {
                                                        badge_chip(
                                                            ui,
                                                            "✔",
                                                            tema.sucesso.para_color32_alfa(32),
                                                            tema.sucesso.para_color32(),
                                                        );
                                                    } else if self.vista == Vista::Atualizacoes {
                                                        badge_chip(
                                                            ui,
                                                            "↑",
                                                            tema.aviso.para_color32_alfa(36),
                                                            tema.aviso.para_color32(),
                                                        );
                                                    } else if self.vista == Vista::Orfaos {
                                                        badge_chip(
                                                            ui,
                                                            &tr("Orphan"),
                                                            tema.perigo.para_color32_alfa(32),
                                                            tema.perigo.para_color32(),
                                                        );
                                                    }
                                                },
                                            );

                                            ui.add_space(12.0);

                                            // Coluna 2: Descrição alinhada à esquerda com word-wrap
                                            let sub = if pkg.comment.is_empty() {
                                                &pkg.origin
                                            } else {
                                                &pkg.comment
                                            };
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(largura_desc, 18.0),
                                                Layout::left_to_right(Align::Min),
                                                |ui| {
                                                    ui.set_min_width(largura_desc);
                                                    ui.set_max_width(largura_desc);
                                                    let texto_desc = if let Some(hint) = match_hint {
                                                        format!("{hint} · {sub}")
                                                    } else {
                                                        sub.to_string()
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(texto_desc).size(12.5).color(
                                                                if match_hint.is_some() {
                                                                    tema.texto_principal
                                                                        .para_color32()
                                                                } else {
                                                                    tema.texto_secundario
                                                                        .para_color32()
                                                                },
                                                            ),
                                                        )
                                                        .wrap(),
                                                    );
                                                },
                                            );
                                        });
                                    });

                                let hit = ui
                                    .interact(frame_resp.response.rect, row_id, Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if hit.double_clicked() {
                                    self.abrir_detalhes_pacote(pkg.name.clone());
                                } else if hit.clicked() {
                                    self.selecionar_pacote(pkg.name.clone());
                                }
                            }
                        });
                });
                if mudar_para_disponiveis {
                    self.carregar_vista(ctx, Vista::Disponiveis);
                }
            });

        // ====================================================================
        // ESCAPE POR DEFEITO FECHA O DIÁLOGO MAIS ACIMA + BACKDROP MODAL
        // ====================================================================
        if !ocupado && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let fechou = if self.confirmar_remocao.is_some() {
                self.confirmar_remocao = None;
                true
            } else if self.manual_modal.is_some() {
                self.manual_modal = None;
                true
            } else if self.detalhes_modal.is_some() {
                self.detalhes_modal = None;
                true
            } else if self.mostrar_manifesto {
                self.mostrar_manifesto = false;
                true
            } else if self.mostrar_prefs {
                self.mostrar_prefs = false;
                true
            } else {
                false
            };
            if fechou {
                ctx.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                });
            }
        }

        let ha_modal_aberta = self.detalhes_modal.is_some()
            || self.manual_modal.is_some()
            || self.mostrar_manifesto
            || self.mostrar_prefs
            || self.confirmar_remocao.is_some()
            || self.tarefa_em_curso.is_some();
        if ha_modal_aberta {
            let escuro = matches!(tema.modo, ModoTema::Escuro);
            let cor_scrim = egui::Color32::from_black_alpha(if escuro { 130 } else { 80 });
            egui::Area::new(egui::Id::new("pkgui_modal_scrim"))
                .order(egui::Order::Middle)
                .fixed_pos(egui::Pos2::ZERO)
                .interactable(true)
                .show(ctx, |ui| {
                    let rect = ctx.screen_rect();
                    ui.allocate_rect(rect, Sense::click());
                    ui.painter().rect_filled(rect, 0.0, cor_scrim);
                });
        }

        // ====================================================================
        // 4. JANELA MODAL DE DETALHES DO PACOTE (dimensionável + adaptativa)
        // ====================================================================
        let mut navegar_para_dep: Option<String> = None;
        let mut acao_detalhe_instalar: Option<String> = None;
        let mut acao_detalhe_remover: Option<String> = None;
        let mut acao_detalhe_reinstalar: Option<String> = None;
        let mut acao_detalhe_auto: Option<(String, bool)> = None;
        let mut acao_registar_manifesto: Option<String> = None;
        let mut abrir_manual_detalhe: Option<PackageDetails> = None;
        let mut fechar_detalhes = false;

        if let Some(d) = self.detalhes_modal.clone() {
            let mut aberto = true;
            let manifesto = self.manifestos.get(&d.name).cloned();
            let critico = is_critical_package(&d.name);
            let screen = ctx.screen_rect();
            let modal_w = 620.0_f32.min((screen.width() - 40.0).max(400.0));
            let modal_h = (screen.height() - 60.0).clamp(340.0, 600.0);
            let center = screen.center();
            let pos_inicial = egui::pos2(
                (center.x - modal_w * 0.5).max(16.0),
                (center.y - modal_h * 0.5).max(28.0),
            );

            egui::Window::new(&d.name)
                .id(egui::Id::new("janela_detalhes_pacote"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_window_frame(ctx, &tema))
                .default_pos(pos_inicial)
                .default_size([modal_w, modal_h])
                .min_size([420.0, 340.0])
                .max_height((screen.height() - 32.0).max(360.0))
                .collapsible(false)
                .resizable(true)
                .movable(true)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if ocupado || self.confirmar_remocao.is_some() || self.manual_modal.is_some() {
                        ui.disable();
                    }

                    if render_cabecalho_modal(ui, &tema, icons::PACKAGE, &d.name, true) {
                        aberto = false;
                    }

                    egui::Frame::NONE
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    let altura_scroll = if d.installed {
                        (modal_h - 190.0).max(160.0)
                    } else {
                        (modal_h - 148.0).max(180.0)
                    };
                    egui::ScrollArea::vertical()
                        .max_height(altura_scroll)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;

                            // Cartão de cabeçalho limpo com ícone fixo 48x48, título, badges e resumo
                            egui::Frame::NONE
                                .fill(fundo_sidebar.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.separador.para_color32()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(14, 12))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 14.0;
                                        egui::Frame::NONE
                                            .fill(tema.destaque.para_color32_alfa(28))
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                tema.destaque.para_color32_alfa(80),
                                            ))
                                            .corner_radius(CornerRadius::same(12))
                                            .show(ui, |ui| {
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(48.0, 48.0),
                                                    Layout::centered_and_justified(
                                                        egui::Direction::LeftToRight,
                                                    ),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(icons::PACKAGE)
                                                                .size(22.0)
                                                                .color(tema.destaque.para_color32()),
                                                        );
                                                    },
                                                );
                                            });

                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.label(RichText::new(&d.name).size(18.0).strong());
                                                if d.installed {
                                                    badge_chip(
                                                        ui,
                                                        &tr("Installed_badge"),
                                                        tema.sucesso.para_color32_alfa(30),
                                                        tema.sucesso.para_color32(),
                                                    );
                                                    if d.automatic {
                                                        badge_chip(
                                                            ui,
                                                            &tr("Auto"),
                                                            tema.aviso.para_color32_alfa(30),
                                                            tema.aviso.para_color32(),
                                                        );
                                                    } else {
                                                        badge_chip(
                                                            ui,
                                                            &tr("Manual"),
                                                            tema.destaque.para_color32_alfa(26),
                                                            tema.destaque.para_color32(),
                                                        );
                                                    }
                                                } else {
                                                    badge_chip(
                                                        ui,
                                                        &tr("Not installed"),
                                                        tema.borda.para_color32_alfa(80),
                                                        tema.texto_secundario.para_color32(),
                                                    );
                                                }
                                                if critico {
                                                    badge_chip(
                                                        ui,
                                                        &icone_txt(
                                                            icons::LOCK,
                                                            &tr("Protected Package"),
                                                        ),
                                                        tema.perigo.para_color32_alfa(26),
                                                        tema.perigo.para_color32(),
                                                    );
                                                }
                                            });
                                            if !d.version.is_empty() {
                                                ui.label(
                                                    RichText::new(&d.version)
                                                        .monospace()
                                                        .size(12.0)
                                                        .color(tema.texto_secundario.para_color32()),
                                                );
                                            }
                                            if !d.comment.is_empty() {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&d.comment)
                                                            .size(12.5)
                                                            .color(
                                                                tema.texto_secundario.para_color32(),
                                                            ),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        });
                                    });
                                });

                            // Cartão de metadados compactos (espaçamento scoped só às linhas KV)
                            egui::Frame::NONE
                                .fill(tema.fundo_janela.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    ui.spacing_mut().interact_size.y = 18.0;
                                    let mut primeiro = true;
                                    let mut add_kv = |ui: &mut egui::Ui, k: &str, v: &str| {
                                        if v.trim().is_empty() {
                                            return;
                                        }
                                        if !primeiro {
                                            linha_separadora(ui, &tema);
                                        }
                                        primeiro = false;
                                        linha_kv(ui, &tema, k, v);
                                    };
                                    add_kv(ui, &tr("Origin"), &d.origin);
                                    add_kv(ui, &tr("Categories"), &d.categories.join(", "));
                                    add_kv(ui, &tr("Maintainer"), &d.maintainer);
                                    add_kv(ui, &tr("License"), &d.licenses.join(", "));
                                    add_kv(ui, &tr("Architecture"), &d.arch);
                                    add_kv(ui, &tr("Size"), &d.size);
                                    if d.installed {
                                        let modo_auto = if d.automatic {
                                            tr("Automatic dependency")
                                        } else {
                                            tr("Explicitly installed")
                                        };
                                        add_kv(ui, &tr("Install mode"), &modo_auto);
                                    }
                                    if !d.www.is_empty() && d.www != "UNKNOWN" {
                                        add_kv(ui, &tr("Website"), &d.www);
                                    }
                                });

                            // Secções expansíveis em cartões discretos
                            egui::Frame::NONE
                                .fill(tema.fundo_janela.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 4.0;

                                    egui::CollapsingHeader::new(format!(
                                        "{} ({})",
                                        tr("Dependencies"),
                                        d.depends.len()
                                    ))
                                    .default_open(true)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 3.0;
                                        if d.depends.is_empty() {
                                            ui.label(
                                                RichText::new(tr("No dependencies."))
                                                    .size(12.0)
                                                    .color(tema.texto_secundario.para_color32()),
                                            );
                                        } else {
                                            for (dep, ver) in &d.depends {
                                                ui.horizontal(|ui| {
                                                    if ui.link(dep).clicked() {
                                                        navegar_para_dep = Some(dep.clone());
                                                    }
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(ver)
                                                                    .monospace()
                                                                    .size(11.5)
                                                                    .color(
                                                                        tema.texto_secundario
                                                                            .para_color32(),
                                                                    ),
                                                            );
                                                        },
                                                    );
                                                });
                                            }
                                        }
                                    });

                                    linha_separadora(ui, &tema);

                                    egui::CollapsingHeader::new(format!(
                                        "{} ({})",
                                        tr("Reverse dependencies"),
                                        d.required_by.len()
                                    ))
                                    .default_open(false)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 3.0;
                                        if d.required_by.is_empty() {
                                            ui.label(
                                                RichText::new(tr(
                                                    "No packages depend on this one.",
                                                ))
                                                .size(12.0)
                                                .color(tema.texto_secundario.para_color32()),
                                            );
                                        } else {
                                            for (dep, ver) in &d.required_by {
                                                ui.horizontal(|ui| {
                                                    if ui.link(dep).clicked() {
                                                        navegar_para_dep = Some(dep.clone());
                                                    }
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(ver)
                                                                    .monospace()
                                                                    .size(11.5)
                                                                    .color(
                                                                        tema.texto_secundario
                                                                            .para_color32(),
                                                                    ),
                                                            );
                                                        },
                                                    );
                                                });
                                            }
                                        }
                                    });

                                    if !d.description.is_empty() && d.description != d.comment {
                                        linha_separadora(ui, &tema);
                                        egui::CollapsingHeader::new(tr("Description"))
                                            .default_open(false)
                                            .show(ui, |ui| {
                                                ui.add(egui::Label::new(&d.description).wrap());
                                            });
                                    }

                                    linha_separadora(ui, &tema);

                                    egui::CollapsingHeader::new(tr("Package Manifest"))
                                        .default_open(manifesto.is_some())
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            if let Some(m) = &manifesto {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "NOVOS: {} · PARTILHADOS: {} · $HOME: {}",
                                                        m.novos.len(),
                                                        m.partilhados.len(),
                                                        m.home_configs.len()
                                                    ))
                                                    .strong()
                                                    .size(12.0),
                                                );
                                                for n in m.novos.iter().take(15) {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "+ {}",
                                                            n.caminho.display()
                                                        ))
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(tema.sucesso.para_color32()),
                                                    );
                                                }
                                                if m.novos.len() > 15 {
                                                    ui.label(tr_fmt(
                                                        "... and {count} more NOVOS files",
                                                        &[(
                                                            "{count}",
                                                            &(m.novos.len() - 15).to_string(),
                                                        )],
                                                    ));
                                                }
                                                for p in m.partilhados.iter().take(15) {
                                                    let refs: Vec<String> =
                                                        p.referenced_by.iter().cloned().collect();
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "* {} ({})",
                                                            p.caminho.display(),
                                                            refs.join(", ")
                                                        ))
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(tema.destaque.para_color32()),
                                                    );
                                                }
                                                for h in &m.home_configs {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "~ ~/{h} ({})",
                                                            tr("protected")
                                                        ))
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(
                                                            tema.texto_secundario.para_color32(),
                                                        ),
                                                    );
                                                }
                                            } else {
                                                ui.label(
                                                    RichText::new(tr(
                                                        "No manifest recorded for this package yet.",
                                                    ))
                                                    .size(12.0)
                                                    .color(tema.texto_secundario.para_color32()),
                                                );
                                                if d.installed
                                                    && botao_neutro(
                                                        ui,
                                                        &tema,
                                                        &icone_txt(
                                                            icons::PLUS,
                                                            &tr("Register Manifest Now"),
                                                        ),
                                                    )
                                                    .clicked()
                                                {
                                                    acao_registar_manifesto = Some(d.name.clone());
                                                }
                                            }
                                        });
                                });
                        });

                    ui.add_space(8.0);
                    linha_separadora(ui, &tema);
                    ui.add_space(8.0);

                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if d.installed {
                            // Fila 1 (ferramentas do pacote instalado): Marcar/Desmarcar Automático + Manual (man)
                            let avail_w = ui.available_width();
                            let col_w = ((avail_w - 8.0) * 0.5).max(120.0);
                            let (inativo, _, _) = tema.estados_botao();
                            let (a_ico, a_txt) = if d.automatic {
                                (icons::SHIELD_CHECK, tr("Mark Manual"))
                            } else {
                                (icons::GEAR, tr("Mark Auto"))
                            };
                            ui.horizontal(|ui| {
                                let btn_auto = egui::Button::new(
                                    RichText::new(icone_txt(a_ico, &a_txt))
                                        .color(tema.texto_principal.para_color32()),
                                )
                                .fill(inativo.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(tema.raio_widget))
                                .min_size(egui::vec2(col_w, 32.0));
                                if ui.add(btn_auto).clicked() {
                                    acao_detalhe_auto = Some((d.name.clone(), !d.automatic));
                                }

                                // Botão Manual (man) visível apenas em pacotes instalados
                                let btn_manual = egui::Button::new(
                                    RichText::new(icone_txt(
                                        icons::BOOK_OPEN,
                                        &tr("Manual (man)"),
                                    ))
                                    .color(tema.texto_principal.para_color32()),
                                )
                                .fill(inativo.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(tema.raio_widget))
                                .min_size(egui::vec2(col_w, 32.0));
                                if ui.add(btn_manual).clicked() {
                                    abrir_manual_detalhe = Some(d.clone());
                                }
                            });

                            ui.add_space(6.0);

                            // Fila 2 (ações principais): Cancelar à esquerda + Reinstalar e Remover à direita
                            ui.horizontal(|ui| {
                                if botao_neutro(ui, &tema, &icone_txt(icons::X, &tr("Cancel")))
                                    .on_hover_text("Esc")
                                    .clicked()
                                {
                                    fechar_detalhes = true;
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if critico {
                                        ui.add_enabled(
                                            false,
                                            egui::Button::new(icone_txt(
                                                icons::LOCK,
                                                &tr("Protected Package"),
                                            ))
                                            .corner_radius(CornerRadius::same(8)),
                                        );
                                    } else {
                                        let rotulo = if self.dry_run {
                                            tr("Simulate Removal")
                                        } else {
                                            tr("Remove")
                                        };
                                        if botao_perigo(
                                            ui,
                                            &tema,
                                            &icone_txt(icons::TRASH, &rotulo),
                                        )
                                        .clicked()
                                        {
                                            acao_detalhe_remover = Some(d.name.clone());
                                        }
                                    }
                                    let rotulo_reinst = if self.dry_run {
                                        tr("Simulate Reinstall")
                                    } else {
                                        tr("Reinstall")
                                    };
                                    if botao_neutro(
                                        ui,
                                        &tema,
                                        &icone_txt(icons::ARROWS_CLOCKWISE, &rotulo_reinst),
                                    )
                                    .clicked()
                                    {
                                        acao_detalhe_reinstalar = Some(d.name.clone());
                                    }
                                });
                            });
                        } else {
                            // Pacotes disponíveis: mantém exatamente uma fila (Cancelar + Instalar)
                            ui.horizontal(|ui| {
                                if botao_neutro(ui, &tema, &icone_txt(icons::X, &tr("Cancel")))
                                    .on_hover_text("Esc")
                                    .clicked()
                                {
                                    fechar_detalhes = true;
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let rotulo = if self.dry_run {
                                        tr("Simulate Install")
                                    } else {
                                        tr("Install")
                                    };
                                    if botao_destaque(
                                        ui,
                                        &tema,
                                        &icone_txt(icons::DOWNLOAD_SIMPLE, &rotulo),
                                    )
                                    .clicked()
                                    {
                                        acao_detalhe_instalar = Some(d.name.clone());
                                    }
                                });
                            });
                        }
                    });
                        });
                });

            if !aberto || fechar_detalhes {
                self.detalhes_modal = None;
            }
        }

        if let Some(d_man) = abrir_manual_detalhe {
            self.abrir_manual_pacote(&d_man);
        }
        if let Some(dep) = navegar_para_dep {
            self.abrir_detalhes_pacote(dep);
        }
        if let Some(nome) = acao_registar_manifesto {
            match self.registar_manifesto_para_instalado(&nome) {
                Ok((novos, partilhados)) => {
                    self.aviso_estado = Some(tr_fmt(
                        "Manifest registered for {name}: {novos} NOVOS, {part} PARTILHADOS.",
                        &[
                            ("{name}", &nome),
                            ("{novos}", &novos.to_string()),
                            ("{part}", &partilhados.to_string()),
                        ],
                    ));
                }
                Err(e) => self.erro_atual = Some(e),
            }
        }
        if let Some(nome) = acao_detalhe_instalar {
            self.executar_instalacao(ctx, &nome);
        }
        if let Some(nome) = acao_detalhe_reinstalar {
            self.executar_reinstalacao(ctx, &nome);
        }
        if let Some((nome, auto)) = acao_detalhe_auto {
            self.executar_alterar_automatico(ctx, &nome, auto);
        }
        if let Some(nome) = acao_detalhe_remover {
            self.preparar_remocao(&nome);
        }

        // ====================================================================
        // 4B. JANELA MODAL DE MANUAL LOCAL (`man` apenas instalado)
        // ====================================================================
        if let Some(mut man) = self.manual_modal.take() {
            let mut aberto = true;
            let mut fechar_manual = false;
            let screen = ctx.screen_rect();
            let modal_w = 720.0_f32.min((screen.width() - 40.0).max(460.0));
            let modal_h = (screen.height() - 56.0).clamp(380.0, 620.0);
            let center = screen.center();
            let pos_inicial = egui::pos2(
                (center.x - modal_w * 0.5).max(16.0),
                (center.y - modal_h * 0.5).max(24.0),
            );
            let titulo_modal = if man.titulo_atual.is_empty() {
                format!("{} — {}", tr("Manual (man)"), man.pacote)
            } else {
                format!("{} — {}", tr("Manual (man)"), man.titulo_atual)
            };

            egui::Window::new(&titulo_modal)
                .id(egui::Id::new("janela_manual_modal"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_window_frame(ctx, &tema))
                .default_pos(pos_inicial)
                .default_size([modal_w, modal_h])
                .min_size([460.0, 360.0])
                .max_height((screen.height() - 32.0).max(360.0))
                .collapsible(false)
                .resizable(true)
                .movable(true)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if render_cabecalho_modal(ui, &tema, icons::BOOK_OPEN, &titulo_modal, true) {
                        aberto = false;
                    }

                    egui::Frame::NONE
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;

                            if !man.paginas.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                    for (idx, pag) in man.paginas.iter().enumerate() {
                                        let ativo = man.pagina_ativa == Some(idx);
                                        let btn = egui::Button::new(
                                            RichText::new(&pag.title).size(12.0).color(if ativo {
                                                tema.destaque.para_color32()
                                            } else {
                                                tema.texto_principal.para_color32()
                                            }),
                                        )
                                        .fill(if ativo {
                                            tema.destaque.para_color32_alfa(28)
                                        } else {
                                            tema.fundo_janela.para_color32()
                                        })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if ativo {
                                                tema.destaque.para_color32()
                                            } else {
                                                tema.borda.para_color32()
                                            },
                                        ))
                                        .corner_radius(CornerRadius::same(7));

                                        if ui.add(btn).clicked() {
                                            man.pagina_ativa = Some(idx);
                                            man.titulo_atual = pag.title.clone();
                                            man.comando_pesquisa = pag.name.clone();
                                            match read_man_page_by_path(&pag.path) {
                                                Ok(txt) => {
                                                    man.conteudo = txt;
                                                    man.erro = None;
                                                }
                                                Err(e) => {
                                                    man.conteudo.clear();
                                                    man.erro = Some(e.to_string());
                                                }
                                            }
                                        }
                                    }
                                });
                            }

                            // Barra de consulta a qualquer comando instalado (ex.: uname, nc, pkg) + filtro na página
                            let mut submeter_cmd = false;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                egui::Frame::NONE
                                    .fill(tema.fundo_texto.para_color32())
                                    .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("man")
                                                    .monospace()
                                                    .strong()
                                                    .size(12.0)
                                                    .color(tema.destaque.para_color32()),
                                            );
                                            let resp = campo_pesquisa_editavel(
                                                ui,
                                                "manual_cmd_input",
                                                &mut man.comando_pesquisa,
                                                180.0,
                                                &tr("System command (e.g. uname, nc)..."),
                                            );
                                            if resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submeter_cmd = true;
                                            }
                                        });
                                    });

                                if botao_neutro(
                                    ui,
                                    &tema,
                                    &icone_txt(icons::MAGNIFYING_GLASS, &tr("Open")),
                                )
                                .clicked()
                                {
                                    submeter_cmd = true;
                                }

                                egui::Frame::NONE
                                    .fill(tema.fundo_texto.para_color32())
                                    .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(icons::MAGNIFYING_GLASS)
                                                    .size(12.5)
                                                    .color(tema.texto_secundario.para_color32()),
                                            );
                                            campo_pesquisa_editavel(
                                                ui,
                                                "manual_filter_input",
                                                &mut man.filtro_texto,
                                                165.0,
                                                &tr("Filter in manual..."),
                                            );
                                        });
                                    });
                            });

                            if submeter_cmd {
                                let q = man.comando_pesquisa.trim().to_string();
                                if !q.is_empty() {
                                    man.pagina_ativa = None;
                                    match read_local_man_command(&q) {
                                        Ok((titulo, txt)) => {
                                            man.titulo_atual = titulo;
                                            man.conteudo = txt;
                                            man.erro = None;
                                        }
                                        Err(e) => {
                                            man.titulo_atual = q;
                                            man.conteudo.clear();
                                            man.erro = Some(e);
                                        }
                                    }
                                }
                            }

                            linha_separadora(ui, &tema);

                            let altura_scroll = (modal_h - 210.0).max(160.0);
                            egui::Frame::NONE
                                .fill(tema.fundo_janela.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    egui::ScrollArea::vertical()
                                        .max_height(altura_scroll)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            if let Some(err) = &man.erro {
                                                ui.label(
                                                    RichText::new(err)
                                                        .size(12.5)
                                                        .color(tema.texto_secundario.para_color32()),
                                                );
                                            } else if man.conteudo.is_empty() {
                                                ui.label(
                                                    RichText::new(tr(
                                                        "No manual pages found in this package.",
                                                    ))
                                                    .size(12.5)
                                                    .color(tema.texto_secundario.para_color32()),
                                                );
                                            } else {
                                                let filtro = man.filtro_texto.trim().to_lowercase();
                                                let texto_exibir = if filtro.is_empty() {
                                                    man.conteudo.clone()
                                                } else {
                                                    let filtradas: Vec<&str> = man
                                                        .conteudo
                                                        .lines()
                                                        .filter(|l| {
                                                            l.to_lowercase().contains(&filtro)
                                                        })
                                                        .collect();
                                                    if filtradas.is_empty() {
                                                        tr("No matching lines in this manual.")
                                                    } else {
                                                        filtradas.join("\n")
                                                    }
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(texto_exibir)
                                                            .monospace()
                                                            .size(12.0),
                                                    )
                                                    .selectable(true)
                                                    .wrap(),
                                                );
                                            }
                                        });
                                });

                            ui.add_space(4.0);
                            linha_separadora(ui, &tema);
                            ui.add_space(4.0);
                            ui.scope(|ui| {
                                ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), 34.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if botao_neutro(
                                            ui,
                                            &tema,
                                            &icone_txt(icons::X, &tr("Close")),
                                        )
                                        .on_hover_text("Esc")
                                        .clicked()
                                        {
                                            fechar_manual = true;
                                        }
                                    },
                                );
                            });
                        });
                });

            if aberto && !fechar_manual {
                self.manual_modal = Some(man);
            }
        }

        // ====================================================================
        // 5. JANELA MODAL "Manifesto" (dimensionável, fecha com Close/X/Esc)
        // ====================================================================
        let mut auditar_selecionado_no_manifesto: Option<String> = None;
        if self.mostrar_manifesto {
            let mut aberto = self.mostrar_manifesto;
            let mut fechar_manifesto = false;
            let screen = ctx.screen_rect();
            let modal_w = 740.0_f32.min((screen.width() - 40.0).max(480.0));
            let modal_h = (screen.height() - 60.0).clamp(360.0, 580.0);
            let center = screen.center();
            let pos_inicial = egui::pos2(
                (center.x - modal_w * 0.5).max(16.0),
                (center.y - modal_h * 0.5).max(28.0),
            );

            egui::Window::new(tr("Manifest"))
                .id(egui::Id::new("janela_manifesto_modal"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_window_frame(ctx, &tema))
                .default_pos(pos_inicial)
                .default_size([modal_w, modal_h])
                .min_size([480.0, 360.0])
                .max_height((screen.height() - 32.0).max(360.0))
                .collapsible(false)
                .resizable(true)
                .movable(true)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if render_cabecalho_modal(ui, &tema, icons::FILE_TEXT, &tr("Manifest"), true) {
                        aberto = false;
                    }

                    egui::Frame::NONE
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    // Faixa superior de armazenamento + ação rápida
                    egui::Frame::NONE
                        .fill(fundo_sidebar.para_color32())
                        .stroke(Stroke::new(1.0_f32, tema.separador.para_color32()))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(icons::FILE_TEXT)
                                        .size(15.0)
                                        .color(tema.destaque.para_color32()),
                                );
                                let storage_path = self.repo.diretorio().display().to_string();
                                ui.label(
                                    RichText::new(tr_fmt(
                                        "Storage: {path}",
                                        &[("{path}", &storage_path)],
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(tema.texto_secundario.para_color32()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(sel_nome) = &self.selecionado {
                                        if self.installed_names.contains(sel_nome)
                                            && !self.manifestos.contains_key(sel_nome)
                                            && botao_neutro(
                                                ui,
                                                &tema,
                                                &icone_txt(
                                                    icons::PLUS,
                                                    &tr_fmt(
                                                        "Register {name}",
                                                        &[("{name}", sel_nome)],
                                                    ),
                                                ),
                                            )
                                            .clicked()
                                        {
                                            auditar_selecionado_no_manifesto =
                                                Some(sel_nome.clone());
                                        }
                                    }
                                });
                            });
                        });

                    ui.add_space(8.0);

                    // Barra de filtro repartida por toda a largura: pesquisa à esquerda + chips espaçados até à direita
                    ui.scope(|ui| {
                        let avail_w = ui.available_width();
                        let search_box_w = (avail_w * 0.34).clamp(170.0, 240.0);
                        ui.spacing_mut().item_spacing.x = 12.0;
                        ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
                        ui.horizontal(|ui| {
                            egui::Frame::NONE
                                .fill(tema.fundo_texto.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.label(
                                            RichText::new(icons::MAGNIFYING_GLASS)
                                                .size(13.0)
                                                .color(tema.texto_secundario.para_color32()),
                                        );
                                        campo_pesquisa_editavel(
                                            ui,
                                            "pesquisa_manifesto_input",
                                            &mut self.filtro_manifesto_texto,
                                            search_box_w,
                                            &tr("Filter package or path..."),
                                        );
                                    });
                                });

                            let seg_total_w = ui.available_width().max(240.0);
                            egui::Frame::NONE
                                .fill(tema.fundo_janela.para_color32())
                                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(3))
                                .show(ui, |ui| {
                                    let inner_w = (seg_total_w - 8.0).max(220.0);
                                    let btn_w = ((inner_w - 12.0) / 4.0).max(52.0);
                                    ui.set_min_width(inner_w);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        for (rotulo, f) in [
                                            (tr("All"), FiltroManifesto::Todos),
                                            ("NOVOS".to_string(), FiltroManifesto::Novos),
                                            (
                                                "PARTILHADOS".to_string(),
                                                FiltroManifesto::Partilhados,
                                            ),
                                            ("$HOME".to_string(), FiltroManifesto::Home),
                                        ] {
                                            let ativo = self.filtro_manifesto == f;
                                            let btn = egui::Button::new(
                                                RichText::new(rotulo).size(12.0).color(if ativo {
                                                    tema.texto_principal.para_color32()
                                                } else {
                                                    tema.texto_secundario.para_color32()
                                                }),
                                            )
                                            .fill(if ativo {
                                                tema.fundo_cartao.para_color32()
                                            } else {
                                                egui::Color32::TRANSPARENT
                                            })
                                            .stroke(if ativo {
                                                Stroke::new(1.0_f32, tema.borda.para_color32())
                                            } else {
                                                Stroke::NONE
                                            })
                                            .corner_radius(CornerRadius::same(6))
                                            .min_size(egui::vec2(btn_w, 24.0));
                                            if ui.add(btn).clicked() {
                                                self.filtro_manifesto = f;
                                            }
                                        }
                                    });
                                });
                        });
                    });

                    ui.add_space(8.0);
                    linha_separadora(ui, &tema);
                    ui.add_space(8.0);

                    let altura_scroll = (modal_h - 235.0).max(150.0);
                    egui::ScrollArea::vertical()
                        .max_height(altura_scroll)
                        .show(ui, |ui| {
                            if self.manifestos.is_empty() {
                                cartao_frame(&tema).show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        RichText::new(tr("No manifests recorded yet."))
                                            .strong()
                                            .size(14.5),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(tr(
                                            "Manifests are created automatically when installing a package via PkGUI or pkgui install.",
                                        ))
                                        .color(tema.texto_secundario.para_color32()),
                                    );
                                });
                                return;
                            }

                            let q = self.filtro_manifesto_texto.trim().to_lowercase();
                            let mut ordenados: Vec<&ManifestoPacote> =
                                self.manifestos.values().collect();
                            ordenados.sort_by(|a, b| {
                                b.atualizado_em
                                    .cmp(&a.atualizado_em)
                                    .then_with(|| a.pacote.cmp(&b.pacote))
                            });

                            for m in ordenados {
                                let matches_pkg = q.is_empty()
                                    || m.pacote.to_lowercase().contains(&q)
                                    || m.todos_recursos().any(|r| {
                                        r.caminho.to_string_lossy().to_lowercase().contains(&q)
                                    });
                                if !matches_pkg {
                                    continue;
                                }

                                egui::Frame::NONE
                                    .fill(tema.fundo_janela.para_color32())
                                    .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::same(12))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&m.pacote).strong().size(14.5),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {} NOVOS · {} PARTILHADOS · {} $HOME",
                                                    m.versao,
                                                    m.novos.len(),
                                                    m.partilhados.len(),
                                                    m.home_configs.len()
                                                ))
                                                .size(11.5)
                                                .color(tema.texto_secundario.para_color32()),
                                            );
                                        });
                                        ui.add_space(6.0);
                                        linha_separadora(ui, &tema);
                                        ui.add_space(6.0);
                                        ui.spacing_mut().item_spacing.y = 3.0;

                                        if matches!(
                                            self.filtro_manifesto,
                                            FiltroManifesto::Todos | FiltroManifesto::Novos
                                        ) {
                                            for n in &m.novos {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "+ [NOVO] {}",
                                                        n.caminho.display()
                                                    ))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(tema.sucesso.para_color32()),
                                                );
                                            }
                                        }
                                        if matches!(
                                            self.filtro_manifesto,
                                            FiltroManifesto::Todos | FiltroManifesto::Partilhados
                                        ) {
                                            for p in &m.partilhados {
                                                let refs: Vec<String> =
                                                    p.referenced_by.iter().cloned().collect();
                                                ui.label(
                                                    RichText::new(format!(
                                                        "* [PARTILHADO] {} ({})",
                                                        p.caminho.display(),
                                                        refs.join(", ")
                                                    ))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(tema.destaque.para_color32()),
                                                );
                                            }
                                        }
                                        if matches!(
                                            self.filtro_manifesto,
                                            FiltroManifesto::Todos | FiltroManifesto::Home
                                        ) {
                                            for h in &m.home_configs {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "~ [$HOME {}] ~/{h}",
                                                        tr("protected")
                                                    ))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(tema.texto_secundario.para_color32()),
                                                );
                                            }
                                        }
                                    });
                                ui.add_space(8.0);
                            }
                        });

                    ui.add_space(8.0);
                    linha_separadora(ui, &tema);
                    ui.add_space(8.0);
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 34.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if botao_neutro(ui, &tema, &icone_txt(icons::X, &tr("Close")))
                                    .on_hover_text("Esc")
                                    .clicked()
                                {
                                    fechar_manifesto = true;
                                }
                            },
                        );
                    });
                        });
                });
            self.mostrar_manifesto = aberto && !fechar_manifesto;
        }

        if let Some(nome) = auditar_selecionado_no_manifesto {
            match self.registar_manifesto_para_instalado(&nome) {
                Ok((novos, partilhados)) => {
                    self.aviso_estado = Some(tr_fmt(
                        "Manifest registered for {name}: {novos} NOVOS, {part} PARTILHADOS.",
                        &[
                            ("{name}", &nome),
                            ("{novos}", &novos.to_string()),
                            ("{part}", &partilhados.to_string()),
                        ],
                    ));
                }
                Err(e) => self.erro_atual = Some(e),
            }
        }

        // ====================================================================
        // 6. JANELA MODAL DE PREFERÊNCIAS (cartões organizados + fecha com Esc)
        // ====================================================================
        if self.mostrar_prefs {
            let mut aberto = self.mostrar_prefs;
            let mut fechar_prefs = false;
            let screen = ctx.screen_rect();
            let modal_w = 430.0_f32.min((screen.width() - 40.0).max(340.0));
            let center = screen.center();
            let pos_inicial =
                egui::pos2((center.x - modal_w * 0.5).max(16.0), (center.y - 165.0).max(40.0));

            egui::Window::new(tr("Preferences"))
                .id(egui::Id::new("janela_prefs_modal"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_window_frame(ctx, &tema))
                .default_pos(pos_inicial)
                .collapsible(false)
                .resizable(false)
                .movable(true)
                .default_width(modal_w)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_min_width(modal_w);
                    if render_cabecalho_modal(ui, &tema, icons::GEAR, &tr("Preferences"), true) {
                        aberto = false;
                    }

                    egui::Frame::NONE
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_min_width(modal_w - 32.0);
                            ui.spacing_mut().item_spacing.y = 8.0;

                    ui.label(RichText::new(tr("Appearance")).strong().size(13.5));
                    egui::Frame::NONE
                        .fill(tema.fundo_janela.para_color32())
                        .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let col_w = ((ui.available_width() - 12.0) / 3.0).max(90.0);
                            ui.spacing_mut().button_padding = egui::vec2(8.0, 6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for (icone, rotulo, modo) in [
                                    (icons::SUN, tr("Light"), ModoTema::Claro),
                                    (icons::MOON, tr("Dark"), ModoTema::Escuro),
                                    (icons::DESKTOP, tr("System"), ModoTema::Sistema),
                                ] {
                                    let ativo = self.prefs.modo_tema == modo;
                                    let btn = egui::Button::new(
                                        RichText::new(icone_txt(icone, &rotulo))
                                            .size(12.5)
                                            .color(if ativo {
                                                tema.destaque.para_color32()
                                            } else {
                                                tema.texto_principal.para_color32()
                                            }),
                                    )
                                    .fill(if ativo {
                                        tema.destaque.para_color32_alfa(28)
                                    } else {
                                        tema.fundo_cartao.para_color32()
                                    })
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if ativo {
                                            tema.destaque.para_color32()
                                        } else {
                                            tema.borda.para_color32()
                                        },
                                    ))
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(egui::vec2(col_w, 32.0));
                                    if ui.add(btn).clicked() {
                                        self.prefs.modo_tema = modo;
                                        persist_settings(self.lang, modo);
                                    }
                                }
                            });
                        });

                    ui.add_space(4.0);
                    ui.label(RichText::new(tr("Language")).strong().size(13.5));
                    egui::Frame::NONE
                        .fill(tema.fundo_janela.para_color32())
                        .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let combo_w = ui.available_width();
                            let texto_selecionado = match self.lang {
                                None => icone_txt(icons::DESKTOP, &tr("System")),
                                Some(loc) => format!("{} ({})", loc.display_name(), loc.gettext_code()),
                            };

                            ui.spacing_mut().button_padding = egui::vec2(10.0, 7.0);
                            let mut escolhido = self.lang;
                            egui::ComboBox::from_id_salt("prefs_lang_combo")
                                .width(combo_w)
                                .selected_text(RichText::new(&texto_selecionado).size(13.0))
                                .show_ui(ui, |ui| {
                                    ui.set_min_width((combo_w - 16.0).max(220.0));
                                    ui.selectable_value(
                                        &mut escolhido,
                                        None,
                                        icone_txt(icons::DESKTOP, &tr("System")),
                                    );
                                    for loc in i18n::available_locales() {
                                        let rotulo =
                                            format!("{} ({})", loc.display_name(), loc.gettext_code());
                                        ui.selectable_value(&mut escolhido, Some(loc), rotulo);
                                    }
                                });

                            if escolhido != self.lang {
                                self.lang = escolhido;
                                i18n::set_locale(escolhido);
                                persist_settings(escolhido, self.prefs.modo_tema);
                            }

                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(tr("Reads language catalogs directly from po/*.po"))
                                    .size(11.5)
                                    .color(tema.texto_secundario.para_color32()),
                            );
                        });

                    ui.add_space(6.0);
                    linha_separadora(ui, &tema);
                    ui.add_space(6.0);
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 34.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if botao_neutro(ui, &tema, &icone_txt(icons::X, &tr("Close")))
                                    .on_hover_text("Esc")
                                    .clicked()
                                {
                                    fechar_prefs = true;
                                }
                            },
                        );
                    });
                        });
                });
            self.mostrar_prefs = aberto && !fechar_prefs;
        }

        // ====================================================================
        // 7. JANELA MODAL DE CONFIRMAÇÃO DE REMOÇÃO + ANÁLISE DE CASCATA
        // ====================================================================
        if let Some(mut conf) = self.confirmar_remocao.clone() {
            let mut aberto = true;
            let mut fechar_conf = false;
            let tem_cascata_critica = conf.cascata.iter().any(|(_, sens)| *sens);

            let titulo_remocao = tr_fmt("Remove {name}", &[("{name}", &conf.pacote)]);
            egui::Window::new(&titulo_remocao)
                .id(egui::Id::new("janela_confirmar_remocao"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_window_frame(ctx, &tema))
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .collapsible(false)
                .resizable(true)
                .default_width(520.0)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if render_cabecalho_modal(ui, &tema, icons::WARNING, &titulo_remocao, true) {
                        aberto = false;
                    }

                    egui::Frame::NONE
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;

                    egui::Frame::NONE
                        .fill(tema.fundo_janela.para_color32())
                        .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if let Some(plano) = &conf.plano {
                                ui.label(
                                    RichText::new(tr_fmt(
                                        "Removing (NOVOS): {novos} · Preserved (PARTILHADOS): {part} · $HOME intact: {home}",
                                        &[
                                            ("{novos}", &plano.remover_novos.len().to_string()),
                                            (
                                                "{part}",
                                                &plano.preservar_partilhados.len().to_string(),
                                            ),
                                            ("{home}", &plano.home_manual.len().to_string()),
                                        ],
                                    ))
                                    .size(12.5),
                                );
                                if !plano.home_manual.is_empty() {
                                    ui.add_space(4.0);
                                    for h in &plano.home_manual {
                                        ui.label(
                                            RichText::new(format!("~/{} ($HOME)", h.display()))
                                                .monospace()
                                                .size(11.5)
                                                .color(tema.texto_secundario.para_color32()),
                                        );
                                    }
                                }
                            } else {
                                ui.label(
                                    RichText::new(tr_fmt(
                                        "Are you sure you want to remove '{name}'?",
                                        &[("{name}", &conf.pacote)],
                                    ))
                                    .size(13.0),
                                );
                            }
                        });

                    if !conf.cascata.is_empty() {
                        egui::Frame::NONE
                            .fill(tema.perigo.para_color32_alfa(20))
                            .stroke(Stroke::new(1.0_f32, tema.perigo.para_color32()))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new(icone_txt(
                                        icons::WARNING,
                                        &tr("Cascade removal warning!"),
                                    ))
                                    .strong()
                                    .size(13.5)
                                    .color(tema.perigo.para_color32()),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(tr_fmt(
                                        "pkg delete will also remove {count} reverse-dependent package(s):",
                                        &[("{count}", &conf.cascata.len().to_string())],
                                    ))
                                    .size(12.5),
                                );
                                let criticos: Vec<&str> = conf
                                    .cascata
                                    .iter()
                                    .filter(|(_, sens)| *sens)
                                    .map(|(n, _)| n.as_str())
                                    .collect();
                                if !criticos.is_empty() {
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(tr(
                                            "Critical desktop/driver packages affected:",
                                        ))
                                        .strong()
                                        .size(12.0)
                                        .color(tema.perigo.para_color32()),
                                    );
                                    ui.label(
                                        RichText::new(criticos.join(", "))
                                            .monospace()
                                            .size(11.5)
                                            .color(tema.perigo.para_color32()),
                                    );
                                }
                                egui::ScrollArea::vertical().max_height(110.0).show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for (dep, sens) in &conf.cascata {
                                        let cor = if *sens {
                                            tema.perigo.para_color32()
                                        } else {
                                            tema.texto_principal.para_color32()
                                        };
                                        ui.label(
                                            RichText::new(format!("• {dep}"))
                                                .monospace()
                                                .size(12.0)
                                                .color(cor),
                                        );
                                    }
                                });
                                ui.label(
                                    RichText::new(tr(
                                        "Tip: To protect a dependency from pkg autoremove, mark it as Manual (pkg set -A 0).",
                                    ))
                                    .size(11.5)
                                    .color(tema.texto_secundario.para_color32()),
                                );
                            });

                        if tem_cascata_critica {
                            if ui
                                .checkbox(
                                    &mut conf.confirmado_cascata,
                                    tr("I understand the cascade impact and want to continue"),
                                )
                                .changed()
                            {
                                self.confirmar_remocao = Some(conf.clone());
                            }
                        }
                    }

                    linha_separadora(ui, &tema);

                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                        ui.horizontal(|ui| {
                            if botao_neutro(ui, &tema, &icone_txt(icons::X, &tr("Cancel")))
                                .on_hover_text("Esc")
                                .clicked()
                            {
                                fechar_conf = true;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let rotulo = if self.dry_run {
                                    tr("Simulate Removal")
                                } else {
                                    tr("Confirm Removal")
                                };
                                let bloqueado = tem_cascata_critica && !conf.confirmado_cascata;
                                ui.add_enabled_ui(!bloqueado, |ui| {
                                    if botao_perigo(ui, &tema, &icone_txt(icons::TRASH, &rotulo))
                                        .clicked()
                                    {
                                        fechar_conf = true;
                                        self.confirmar_e_remover(ctx, conf.clone());
                                    }
                                });
                            });
                        });
                    });
                        });
                });
            if !aberto || fechar_conf {
                self.confirmar_remocao = None;
            }
        }

        // ====================================================================
        // 8. CAIXA DE PROGRESSÃO MODAL + AMPULHETA DURANTE OPERAÇÕES `pkg`
        // ====================================================================
        if let Some(tarefa) = &self.tarefa_em_curso {
            let decorrido = tarefa.inicio.elapsed().as_secs_f32();
            let progresso = (decorrido * 0.45).fract();
            egui::Window::new(&tarefa.titulo)
                .id(egui::Id::new("janela_progresso_pkg"))
                .order(egui::Order::Foreground)
                .title_bar(false)
                .frame(modal_window_frame(ctx, &tema))
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .collapsible(false)
                .resizable(false)
                .default_width(420.0)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_min_width(420.0);
                    render_cabecalho_modal(
                        ui,
                        &tema,
                        icons::ARROWS_CLOCKWISE,
                        &tarefa.titulo,
                        false,
                    );

                    egui::Frame::NONE
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add_space(10.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    ui.label(
                                        RichText::new(&tarefa.detalhe).monospace().size(12.5),
                                    );
                                    ui.add(
                                        egui::ProgressBar::new(progresso)
                                            .animate(true)
                                            .desired_width(340.0),
                                    );
                                    ui.label(
                                        RichText::new(tr_fmt(
                                            "Elapsed time: {secs}s",
                                            &[("{secs}", &format!("{decorrido:.1}"))],
                                        ))
                                        .size(11.5)
                                        .color(tema.texto_secundario.para_color32()),
                                    );
                                });
                            });
                        });
                });
        }
        // Em sessões X11 (FreeBSD XFCE/Xorg), a ativação automática de IME no egui-winit 0.31
        // faz o XIM do winit 0.30 intercetar teclas de navegação (setas, Home, End).
        if cfg!(unix) && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            ctx.output_mut(|o| o.ime = None);
        }
    }
}

fn icone_txt(icone: &str, texto: &str) -> String {
    format!("{icone}  {texto}")
}

fn modal_window_frame(ctx: &egui::Context, tema: &Tema) -> egui::Frame {
    egui::Frame::window(&ctx.style())
        .fill(tema.fundo_cartao.para_color32())
        .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::ZERO)
}

fn cor_barra_titulo_modal(tema: &Tema) -> crate::Rgb {
    match tema.modo {
        ModoTema::Escuro => (30, 30, 32),
        ModoTema::Claro | ModoTema::Sistema => (42, 42, 44),
    }
}

fn render_cabecalho_modal(
    ui: &mut egui::Ui,
    tema: &Tema,
    icone: &str,
    titulo: &str,
    mostrar_fechar: bool,
) -> bool {
    let mut fechar = false;
    let bg = cor_barra_titulo_modal(tema);
    let fg = crate::texto_sobre(bg).para_color32();
    let frame_resp = egui::Frame::NONE
        .fill(bg.para_color32())
        .corner_radius(CornerRadius {
            nw: 12,
            ne: 12,
            sw: 0,
            se: 0,
        })
        .inner_margin(Margin::symmetric(16, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 26.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if mostrar_fechar {
                        let btn = egui::Button::new(RichText::new(icons::X).size(13.5).color(fg))
                            .fill(egui::Color32::from_white_alpha(14))
                            .stroke(Stroke::new(
                                1.0_f32,
                                egui::Color32::from_white_alpha(28),
                            ))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(egui::vec2(26.0, 26.0));
                        if ui.add(btn).on_hover_text("Esc").clicked() {
                            fechar = true;
                        }
                        ui.add_space(6.0);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new(icone).size(15.0).color(fg));
                        ui.add(
                            egui::Label::new(
                                RichText::new(titulo).size(14.0).strong().color(fg),
                            )
                            .truncate(),
                        );
                    });
                },
            );
        });
    let r = frame_resp.response.rect;
    ui.painter().line_segment(
        [egui::pos2(r.left(), r.bottom()), egui::pos2(r.right(), r.bottom())],
        Stroke::new(1.0_f32, tema.borda.para_color32()),
    );
    fechar
}

fn separador_vertical(ui: &mut egui::Ui, tema: &Tema, altura: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(2.0, altura), Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top()),
            egui::pos2(rect.center().x, rect.bottom()),
        ],
        Stroke::new(1.0_f32, tema.separador.para_color32()),
    );
}

impl PkGuiApp {
    fn render_caixa_pesquisa(&mut self, ui: &mut egui::Ui, tema: &Tema, largura: f32) {
        let id = ui.make_persistent_id("pesquisa_principal_input");
        let focado = ui.ctx().memory(|m| m.focused() == Some(id));
        let borda_cor = if focado {
            tema.destaque.para_color32()
        } else {
            tema.borda.para_color32()
        };
        let box_w = (largura - 22.0).max(160.0);

        egui::Frame::NONE
            .fill(tema.fundo_texto.para_color32())
            .stroke(Stroke::new(if focado { 1.5_f32 } else { 1.0_f32 }, borda_cor))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 0))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(box_w, 30.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(icons::MAGNIFYING_GLASS)
                                .size(14.0)
                                .color(if focado {
                                    tema.destaque.para_color32()
                                } else {
                                    tema.texto_secundario.para_color32()
                                }),
                        );
                        let edit_w = (ui.available_width()
                            - if self.pesquisa.is_empty() { 0.0 } else { 24.0 })
                        .max(80.0);
                        let resp = campo_pesquisa_editavel(
                            ui,
                            "pesquisa_principal_input",
                            &mut self.pesquisa,
                            edit_w,
                            &tr("Search packages..."),
                        );
                        if !self.pesquisa.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::X)
                                            .size(13.0)
                                            .color(tema.texto_secundario.para_color32()),
                                    )
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .min_size(egui::vec2(20.0, 24.0)),
                                )
                                .clicked()
                        {
                            self.pesquisa.clear();
                            self.provides_pendente = None;
                            self.provides_hits.clear();
                            self.bin_hits_pendente = None;
                            self.bin_hits.clear();
                            resp.request_focus();
                        }
                    },
                );
            });
    }

    fn render_acoes_topo(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        tema: &Tema,
    ) -> f32 {
        let mut largura_medida = self.largura_acoes_topo;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().button_padding = egui::vec2(12.0, 5.0);
            ui.spacing_mut().interact_size.y = 32.0;

            let resp = ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (btn_inativo, _, _) = tema.estados_botao();

                // 1. Toggle compacto Simulação
                let (dry_fill, dry_stroke, dry_fg) = if self.dry_run {
                    (
                        tema.aviso.para_color32_alfa(30),
                        Stroke::new(1.0_f32, tema.aviso.para_color32()),
                        tema.aviso.para_color32(),
                    )
                } else {
                    (
                        btn_inativo.para_color32(),
                        Stroke::new(1.0_f32, tema.borda.para_color32()),
                        tema.texto_principal.para_color32(),
                    )
                };
                let dry_btn = egui::Button::new(
                    RichText::new(icone_txt(icons::SHIELD_CHECK, &tr("Simulation")))
                        .size(12.0)
                        .color(dry_fg),
                )
                .fill(dry_fill)
                .stroke(dry_stroke)
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(0.0, 32.0));
                if ui.add(dry_btn).on_hover_text("--dry-run").clicked() {
                    self.dry_run = !self.dry_run;
                }

                separador_vertical(ui, tema, 20.0);

                // 2. Ações de sincronização/atualização (ordem coerente left-to-right)
                let refresh_btn = egui::Button::new(
                    RichText::new(icone_txt(icons::ARROWS_CLOCKWISE, &tr("Refresh")))
                        .size(12.5)
                        .color(tema.texto_principal.para_color32()),
                )
                .fill(btn_inativo.para_color32())
                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(0.0, 32.0));
                if ui.add(refresh_btn).clicked() {
                    self.available_cache = None;
                    self.recarregar_manifestos();
                    self.iniciar_indexacao_instalados(ctx);
                    self.carregar_vista(ctx, self.vista);
                }

                let update_btn = egui::Button::new(
                    RichText::new(icone_txt(icons::CLOUD_ARROW_DOWN, &tr("Update All")))
                        .size(12.5)
                        .color(tema.texto_principal.para_color32()),
                )
                .fill(btn_inativo.para_color32())
                .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(0.0, 32.0));
                if ui.add(update_btn).clicked() {
                    if self.dry_run {
                        self.aviso_estado = Some(tr_fmt(
                            "[Simulation] {action}",
                            &[("{action}", "pkg update")],
                        ));
                    } else {
                        let elevacao = self.elevacao;
                        self.iniciar_tarefa(
                            ctx,
                            tr("Synchronizing FreeBSD repositories..."),
                            "pkg update".to_string(),
                            move || match refresh_repositories_with(elevacao) {
                                Ok(()) => ResultadoTarefa::OperacaoConcluida {
                                    aviso: Some(tr("Repositories synchronized.")),
                                    erro: None,
                                    manifestos: None,
                                    instalados: None,
                                    installed_names: None,
                                    limpar_cache_disponiveis: true,
                                    fechar_detalhes: false,
                                    recarregar_vista: true,
                                    atualizar_auto_detalhe: None,
                                },
                                Err(e) => ResultadoTarefa::OperacaoConcluida {
                                    aviso: None,
                                    erro: Some(e.to_string()),
                                    manifestos: None,
                                    instalados: None,
                                    installed_names: None,
                                    limpar_cache_disponiveis: false,
                                    fechar_detalhes: false,
                                    recarregar_vista: false,
                                    atualizar_auto_detalhe: None,
                                },
                            },
                        );
                    }
                }

                let upgrade_fg = crate::texto_sobre(tema.destaque).para_color32();
                let upgrade_btn = egui::Button::new(
                    RichText::new(icone_txt(icons::ARROW_CIRCLE_UP, &tr("Upgrade All")))
                        .size(12.5)
                        .color(upgrade_fg),
                )
                .fill(tema.destaque.para_color32())
                .stroke(Stroke::new(1.0_f32, tema.destaque_clique.para_color32()))
                .corner_radius(CornerRadius::same(8))
                .min_size(egui::vec2(0.0, 32.0));
                if ui.add(upgrade_btn).clicked() {
                    let repo = self.repo.clone();
                    let dry_run = self.dry_run;
                    let elevacao = self.elevacao;
                    let titulo = if dry_run {
                        tr_fmt("[Simulation] {action}", &[("{action}", "pkg upgrade -n")])
                    } else {
                        tr("Upgrading all packages...")
                    };
                    let detalhe = if dry_run {
                        "pkg upgrade -n".to_string()
                    } else {
                        "pkg upgrade -y + NOVOS/PARTILHADOS".to_string()
                    };
                    self.iniciar_tarefa(ctx, titulo, detalhe, move || {
                        let instalados_antes: HashMap<String, Package> = if dry_run {
                            HashMap::new()
                        } else {
                            list_installed_packages()
                                .unwrap_or_default()
                                .into_iter()
                                .map(|p| (p.name.clone(), p))
                                .collect()
                        };
                        match upgrade_all_packages_with(dry_run, elevacao) {
                            Ok(saida) => {
                                if dry_run {
                                    let resumo =
                                        saida.lines().take(4).collect::<Vec<_>>().join(" · ");
                                    let acao = if resumo.is_empty() {
                                        "pkg upgrade -n".to_string()
                                    } else {
                                        format!("pkg upgrade -n: {resumo}")
                                    };
                                    return ResultadoTarefa::OperacaoConcluida {
                                        aviso: Some(tr_fmt(
                                            "[Simulation] {action}",
                                            &[("{action}", &acao)],
                                        )),
                                        erro: None,
                                        manifestos: None,
                                        instalados: None,
                                        installed_names: None,
                                        limpar_cache_disponiveis: false,
                                        fechar_detalhes: false,
                                        recarregar_vista: false,
                                        atualizar_auto_detalhe: None,
                                    };
                                }
                                let erro_reconc =
                                    reconciliar_estado_real_pkg(&repo, &[], &instalados_antes)
                                        .err();
                                let manifestos = repo.carregar_todos().ok();
                                let instalados = list_installed_packages().ok();
                                let installed_names = instalados
                                    .as_ref()
                                    .map(|p| p.iter().map(|x| x.name.clone()).collect());
                                ResultadoTarefa::OperacaoConcluida {
                                    aviso: Some(tr("Packages upgraded successfully.")),
                                    erro: erro_reconc,
                                    manifestos,
                                    instalados,
                                    installed_names,
                                    limpar_cache_disponiveis: true,
                                    fechar_detalhes: false,
                                    recarregar_vista: true,
                                    atualizar_auto_detalhe: None,
                                }
                            }
                            Err(e) => ResultadoTarefa::OperacaoConcluida {
                                aviso: None,
                                erro: Some(e.to_string()),
                                manifestos: None,
                                instalados: None,
                                installed_names: None,
                                limpar_cache_disponiveis: false,
                                fechar_detalhes: false,
                                recarregar_vista: false,
                                atualizar_auto_detalhe: None,
                            },
                        }
                    });
                }
            });
            largura_medida = resp.response.rect.width().max(260.0);
        });
        largura_medida
    }
}

fn sidebar_btn(tema: &Tema, rotulo: &str, largura: f32, ativo: bool) -> egui::Button<'static> {
    let fill = if ativo {
        tema.destaque.para_color32_alfa(38)
    } else {
        tema.fundo_cartao.para_color32()
    };
    let fg = if ativo {
        tema.destaque.para_color32()
    } else {
        tema.texto_principal.para_color32()
    };
    egui::Button::new(RichText::new(rotulo.to_string()).size(13.0).color(fg))
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
        .corner_radius(CornerRadius::same(8))
        .min_size(egui::vec2(largura, 32.0))
}

fn badge_chip(ui: &mut egui::Ui, texto: &str, fill: egui::Color32, fg: egui::Color32) {
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(texto).size(11.0).strong().color(fg));
        });
}

fn linha_kv(ui: &mut egui::Ui, tema: &Tema, chave: &str, valor: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(chave)
                .size(13.0)
                .color(tema.texto_secundario.para_color32()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(valor).monospace().size(12.0)).wrap());
        });
    });
}

fn debug_keys_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("PKGUI_DEBUG_KEYS").is_some())
}

fn salto_palavra_esquerda(texto: &str, pos_chars: usize) -> usize {
    let chars: Vec<char> = texto.chars().collect();
    let mut i = pos_chars.min(chars.len());
    while i > 0 && !chars[i - 1].is_alphanumeric() {
        i -= 1;
    }
    while i > 0 && chars[i - 1].is_alphanumeric() {
        i -= 1;
    }
    i
}

fn salto_palavra_direita(texto: &str, pos_chars: usize) -> usize {
    let chars: Vec<char> = texto.chars().collect();
    let n = chars.len();
    let mut i = pos_chars.min(n);
    while i < n && !chars[i].is_alphanumeric() {
        i += 1;
    }
    while i < n && chars[i].is_alphanumeric() {
        i += 1;
    }
    i
}

fn campo_pesquisa_editavel(
    ui: &mut egui::Ui,
    id_str: &str,
    texto: &mut String,
    largura: f32,
    dica: &str,
) -> egui::Response {
    let id = ui.make_persistent_id(id_str);
    let cursor_antes = egui::TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.char_range());

    let mut key_home = false;
    let mut key_end = false;
    let mut key_left = false;
    let mut key_right = false;
    let mut key_select_all = false;
    let mut word_mod = false;
    let mut shift = false;

    ui.ctx().input(|i| {
        for ev in &i.events {
            if let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } = ev
            {
                let match_k =
                    |alvo: egui::Key| *key == alvo || *physical_key == Some(alvo);
                if match_k(egui::Key::Home) {
                    key_home = true;
                    shift |= modifiers.shift;
                } else if match_k(egui::Key::End) {
                    key_end = true;
                    shift |= modifiers.shift;
                } else if match_k(egui::Key::ArrowLeft) {
                    key_left = true;
                    word_mod |= modifiers.ctrl || modifiers.command;
                    shift |= modifiers.shift;
                } else if match_k(egui::Key::ArrowRight) {
                    key_right = true;
                    word_mod |= modifiers.ctrl || modifiers.command;
                    shift |= modifiers.shift;
                } else if (modifiers.command || modifiers.ctrl) && match_k(egui::Key::A) {
                    key_select_all = true;
                } else if modifiers.ctrl && !modifiers.alt && match_k(egui::Key::B) {
                    key_left = true;
                    shift |= modifiers.shift;
                } else if modifiers.ctrl && !modifiers.alt && match_k(egui::Key::F) {
                    key_right = true;
                    shift |= modifiers.shift;
                } else if modifiers.alt && !modifiers.ctrl && match_k(egui::Key::B) {
                    key_left = true;
                    word_mod = true;
                    shift |= modifiers.shift;
                } else if modifiers.alt && !modifiers.ctrl && match_k(egui::Key::F) {
                    key_right = true;
                    word_mod = true;
                    shift |= modifiers.shift;
                }
            }
        }
    });

    let filtro_setas = egui::EventFilter {
        horizontal_arrows: true,
        ..Default::default()
    };

    let mut output = egui::TextEdit::singleline(texto)
        .id(id)
        .frame(false)
        .desired_width(largura)
        .hint_text(dica)
        .show(ui);

    if output.response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(output.response.id, filtro_setas));

        let cursor_depois = output.state.cursor.char_range();
        let mutou_cursor = cursor_depois != cursor_antes;

        if !mutou_cursor && (key_home || key_end || key_left || key_right || key_select_all) {
            let total = texto.chars().count();
            let atual = cursor_depois.map(|r| r.primary.index).unwrap_or(total);
            let ancora = cursor_depois.map(|r| r.secondary.index).unwrap_or(atual);

            let novo_range = if key_select_all {
                Some(egui::text::CCursorRange {
                    primary: egui::text::CCursor::new(total),
                    secondary: egui::text::CCursor::new(0),
                })
            } else {
                let destino = if key_home {
                    0
                } else if key_end {
                    total
                } else if key_left {
                    if word_mod {
                        salto_palavra_esquerda(texto, atual)
                    } else {
                        atual.saturating_sub(1)
                    }
                } else if key_right {
                    if word_mod {
                        salto_palavra_direita(texto, atual)
                    } else {
                        (atual + 1).min(total)
                    }
                } else {
                    atual
                };

                Some(if shift {
                    egui::text::CCursorRange {
                        primary: egui::text::CCursor::new(destino),
                        secondary: egui::text::CCursor::new(ancora),
                    }
                } else {
                    egui::text::CCursorRange::one(egui::text::CCursor::new(destino))
                })
            };

            if let Some(range) = novo_range {
                output.state.cursor.set_char_range(Some(range));
                output.state.store(ui.ctx(), output.response.id);
                ui.ctx().request_repaint();
            }
        }
    }

    output.response
}

fn registrar_fontes_cjk(fonts: &mut egui::FontDefinitions) {
    let candidatos: &[(&str, &[&str])] = &[
        (
            "freebsd_noto_cjk",
            &[
                "/usr/local/share/fonts/noto/NotoSansCJK-Regular.ttc",
                "/usr/local/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/local/share/fonts/noto/NotoSansCJKsc-Regular.otf",
                "/usr/local/share/fonts/noto/NotoSansCJKjp-Regular.otf",
            ],
        ),
        (
            "freebsd_noto_jp",
            &[
                "/usr/local/share/fonts/noto/NotoSansJP-Regular.otf",
                "/usr/local/share/fonts/noto/NotoSansJP-Regular.ttf",
                "/usr/local/share/fonts/ipa-pgothic/ipagp.ttf",
            ],
        ),
        (
            "freebsd_noto_sc",
            &[
                "/usr/local/share/fonts/noto/NotoSansSC-Regular.otf",
                "/usr/local/share/fonts/noto/NotoSansSC-Regular.ttf",
                "/usr/local/share/fonts/wqy/wqy-zenhei.ttc",
            ],
        ),
        (
            "freebsd_noto_tc",
            &[
                "/usr/local/share/fonts/noto/NotoSansTC-Regular.otf",
                "/usr/local/share/fonts/noto/NotoSansTC-Regular.ttf",
            ],
        ),
        (
            "freebsd_noto_kr",
            &[
                "/usr/local/share/fonts/noto/NotoSansKR-Regular.otf",
                "/usr/local/share/fonts/noto/NotoSansKR-Regular.ttf",
                "/usr/local/share/fonts/unfonts-core/UnDotum.ttf",
            ],
        ),
    ];

    for (nome, caminhos) in candidatos {
        for caminho in *caminhos {
            let Ok(bytes) = std::fs::read(caminho) else {
                continue;
            };
            let font_name = (*nome).to_string();
            fonts.font_data.insert(
                font_name.clone(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push(font_name.clone());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push(font_name);
            break;
        }
    }
}

pub fn executar_gui(
    repo: RepositorioManifestos,
    modo_tema: Option<ModoTema>,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> Result<(), eframe::Error> {
    let opcoes = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1150.0, 750.0]),
        ..Default::default()
    };
    eframe::run_native(
        "PkGUI - FreeBSD Software Manager",
        opcoes,
        Box::new(move |cc| {
            Ok(Box::new(PkGuiApp::new(
                cc, repo, modo_tema, dry_run, elevacao,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{salto_palavra_direita, salto_palavra_esquerda};

    #[test]
    fn navegacao_por_palavra_suporta_utf8() {
        let s = "wireplumber áudio-ctl";
        let total = s.chars().count();
        assert_eq!(salto_palavra_esquerda(s, total), 18);
        assert_eq!(salto_palavra_esquerda(s, 18), 12);
        assert_eq!(salto_palavra_esquerda(s, 12), 0);
        assert_eq!(salto_palavra_direita(s, 0), 11);
        assert_eq!(salto_palavra_direita(s, 11), 17);
        assert_eq!(salto_palavra_direita(s, 17), total);
    }
}
