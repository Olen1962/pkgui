use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

const LOCK_FILENAME: &str = ".pkgui.tx.lock";
const JOURNAL_FILENAME: &str = ".pkgui.tx.journal.json";
const JOURNAL_TMP_FILENAME: &str = ".pkgui.tx.journal.tmp";

static NEXT_TX_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub enum ErroManifesto {
    #[error("Erro de I/O ao aceder a {caminho}: {origem}")]
    Io {
        caminho: PathBuf,
        #[source]
        origem: std::io::Error,
    },
    #[error("Erro de serialização do manifesto: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Manifesto não encontrado para o pacote '{0}'")]
    PacoteNaoEncontrado(String),
    #[error("Caminho inválido ou inseguro: {0}")]
    CaminhoInvalido(String),
}

/// Estado de posse de um recurso no manifesto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum EstadoRecurso {
    /// Introduzido exclusivamente por esta instalação, sem outros utilizadores registados.
    Novos,
    /// Referenciado por mais do que uma instalação (`referenced_by.len() > 1`).
    Partilhados,
}

/// Natureza do recurso rastreado no sistema.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum TipoRecurso {
    Ficheiro,
    Diretorio,
    AcrescimoFicheiro {
        marcador_id: String,
        conteudo: String,
    },
}

/// Entrada individual de recurso num manifesto de pacote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntradaRecurso {
    pub caminho: PathBuf,
    pub natureza: TipoRecurso,
    pub estado: EstadoRecurso,
    /// Pacotes que referenciam este recurso (inclui o próprio pacote).
    pub referenced_by: BTreeSet<String>,
    /// Destaca recursos críticos em `/usr/local/lib` ou `/usr/local/share`.
    pub area_critica: Option<String>,
}

/// Manifesto completo e atualizável de um pacote gerido pelo `pkg`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestoPacote {
    pub pacote: String,
    pub versao: String,
    pub origem_ports: String,
    pub instalado_em: DateTime<Utc>,
    pub atualizado_em: DateTime<Utc>,
    pub novos: Vec<EntradaRecurso>,
    pub partilhados: Vec<EntradaRecurso>,
    /// Caminhos ou padrões em `$HOME` apenas para auditoria manual (nunca removidos).
    pub home_configs: Vec<String>,
}

impl ManifestoPacote {
    pub fn todos_recursos(&self) -> impl Iterator<Item = &EntradaRecurso> {
        self.novos.iter().chain(self.partilhados.iter())
    }

    pub fn reorganizar_listas(&mut self, recursos: Vec<EntradaRecurso>) {
        self.novos.clear();
        self.partilhados.clear();
        for mut r in recursos {
            if r.referenced_by.is_empty() {
                continue;
            }
            if r.referenced_by.len() > 1 {
                r.estado = EstadoRecurso::Partilhados;
                self.partilhados.push(r);
            } else {
                r.estado = EstadoRecurso::Novos;
                self.novos.push(r);
            }
        }
        self.novos.sort_by(|a, b| a.caminho.cmp(&b.caminho));
        self.partilhados.sort_by(|a, b| a.caminho.cmp(&b.caminho));
        self.atualizado_em = Utc::now();
    }
}

/// Política para `home_configs` na substituição/reinstalação de um pacote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoliticaHome {
    /// Preserva todas as configurações `$HOME` existentes e acrescenta novas sem duplicados.
    PreservarEFundir,
    /// Substitui explicitamente a lista de configurações `$HOME`.
    Substituir,
}

/// Entrada proposta para registo durante uma instalação ou substituição.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecursoCandidato {
    pub caminho: PathBuf,
    pub natureza: TipoRecurso,
}

/// Operação de instalação, substituição, reinstalação ou atualização num lote transacional.
#[derive(Debug, Clone)]
pub struct OperacaoPacoteLote {
    pub pacote: String,
    pub versao: String,
    pub origem_ports: String,
    pub candidatos: Vec<RecursoCandidato>,
    pub home_configs: Vec<String>,
    pub politica_home: PoliticaHome,
}

/// Resultado de pré-visualização (`--dry-run` / Simulação) ou execução de instalação/substituição.
#[derive(Debug, Clone)]
pub struct PlanoInstalacao {
    pub pacote: String,
    pub versao: String,
    pub criados_como_novos: Vec<EntradaRecurso>,
    pub promovidos_a_partilhados: Vec<(EntradaRecurso, Vec<String>)>,
    pub recursos_removidos: Vec<EntradaRecurso>,
    pub despromovidos_para_novos: Vec<(PathBuf, String)>,
    pub entradas_obsoletas_removidas: Vec<(String, PathBuf)>,
    pub home_configs: Vec<String>,
}

/// Resultado de pré-visualização (`--dry-run` / Simulação) ou execução de remoção.
#[derive(Debug, Clone)]
pub struct PlanoRemocao {
    pub pacote: String,
    pub remover_novos: Vec<EntradaRecurso>,
    pub preservar_partilhados: Vec<EntradaRecurso>,
    /// Recursos que passarão a ter apenas 1 dono após remoção e voltam a `NOVOS`.
    pub despromover_para_novos: Vec<(PathBuf, String)>,
    /// Ficheiros em `$HOME` detetados para decisão manual (nunca apagados).
    pub home_manual: Vec<PathBuf>,
}

/// Resultado global de uma reconciliação em lote (instalações, substituições, upgrades e remoções).
#[derive(Debug, Clone)]
pub struct PlanoLote {
    pub instalados_ou_atualizados: Vec<PlanoInstalacao>,
    pub removidos: Vec<PlanoRemocao>,
    pub manifestos_gravados: Vec<String>,
    pub manifestos_removidos: Vec<String>,
    pub despromovidos_global: Vec<(PathBuf, String)>,
    pub obsoletos_removidos: Vec<(String, PathBuf)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum EstadoJournal {
    Preparing,
    Prepared,
    RollingBack,
    Committed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum TipoOpJournal {
    Write,
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EntradaJournal {
    pacote: String,
    kind: TipoOpJournal,
    target_path: PathBuf,
    new_path: Option<PathBuf>,
    bak_path: PathBuf,
    existed_before: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JournalTransacao {
    tx_id: String,
    state: EstadoJournal,
    entries: Vec<EntradaJournal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PontoFalhaInjetado {
    Nenhum,
    DurantePreparingAntesStaging,
    DuranteStagingEscritaSegundoFicheiro,
    AntesDeMarcarPrepared,
    NoSegundoRename,
    DuranteRollbackNoSegundoRestauro,
}

struct LockTransacao {
    _file: File,
}

impl LockTransacao {
    fn adquirir(diretorio: &Path) -> Result<Self, ErroManifesto> {
        fs::create_dir_all(diretorio).map_err(|origem| ErroManifesto::Io {
            caminho: diretorio.to_path_buf(),
            origem,
        })?;
        let lock_path = diretorio.join(LOCK_FILENAME);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|origem| ErroManifesto::Io {
                caminho: lock_path.clone(),
                origem,
            })?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(ErroManifesto::Io {
                caminho: lock_path,
                origem: std::io::Error::last_os_error(),
            });
        }
        Ok(Self { _file: file })
    }
}

/// Motor responsável por carregar, reconciliar e gravar manifestos de forma atómica e recuperável.
#[derive(Clone)]
pub struct RepositorioManifestos {
    diretorio: PathBuf,
}

impl RepositorioManifestos {
    pub fn new(diretorio: impl Into<PathBuf>) -> Self {
        Self {
            diretorio: diretorio.into(),
        }
    }

    pub fn diretorio(&self) -> &Path {
        &self.diretorio
    }

    pub fn diretorio_padrao() -> PathBuf {
        let global = PathBuf::from("/var/db/pkgtrace/manifests");
        if unsafe { libc::geteuid() } == 0 {
            return global;
        }
        if let Some(base) = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
            })
        {
            return base.join("pkgui").join("manifests");
        }
        global
    }

    pub fn caminho_manifesto(&self, pacote: &str) -> Result<PathBuf, ErroManifesto> {
        if pacote.is_empty()
            || pacote.contains('/')
            || pacote.contains('\\')
            || pacote.contains("..")
        {
            return Err(ErroManifesto::CaminhoInvalido(pacote.to_string()));
        }
        Ok(self.diretorio.join(format!("{pacote}.json")))
    }

    fn journal_path(&self) -> PathBuf {
        self.diretorio.join(JOURNAL_FILENAME)
    }

    fn journal_tmp_path(&self) -> PathBuf {
        self.diretorio.join(JOURNAL_TMP_FILENAME)
    }

    /// Lê todos os manifestos diretamente sem escrever nem recuperar journal (seguro para Simulação / `--dry-run`).
    pub fn carregar_todos_somente_leitura(
        &self,
    ) -> Result<BTreeMap<String, ManifestoPacote>, ErroManifesto> {
        let mut mapa = BTreeMap::new();
        if !self.diretorio.exists() {
            return Ok(mapa);
        }
        let entradas = fs::read_dir(&self.diretorio).map_err(|origem| ErroManifesto::Io {
            caminho: self.diretorio.clone(),
            origem,
        })?;
        for item in entradas {
            let entry = item.map_err(|origem| ErroManifesto::Io {
                caminho: self.diretorio.clone(),
                origem,
            })?;
            let path = entry.path();
            if !is_manifest_json_file(&path) {
                continue;
            }
            let conteudo = fs::read_to_string(&path).map_err(|origem| ErroManifesto::Io {
                caminho: path.clone(),
                origem,
            })?;
            let manifesto: ManifestoPacote = serde_json::from_str(&conteudo)?;
            mapa.insert(manifesto.pacote.clone(), manifesto);
        }
        Ok(mapa)
    }

    /// Carrega todos os manifestos após garantir recuperação idempotente de qualquer transação pendente.
    pub fn carregar_todos(&self) -> Result<BTreeMap<String, ManifestoPacote>, ErroManifesto> {
        if self.journal_path().exists() || self.journal_tmp_path().exists() {
            let _lock = LockTransacao::adquirir(&self.diretorio)?;
            self.recuperar_transacao_pendente_com_hook(PontoFalhaInjetado::Nenhum)?;
        }
        self.carregar_todos_somente_leitura()
    }

    /// Recupera explicitamente um journal pendente (idempotente).
    pub fn recuperar_transacao_pendente(&self) -> Result<bool, ErroManifesto> {
        if !self.journal_path().exists() && !self.journal_tmp_path().exists() {
            return Ok(false);
        }
        let _lock = LockTransacao::adquirir(&self.diretorio)?;
        self.recuperar_transacao_pendente_com_hook(PontoFalhaInjetado::Nenhum)
    }

    fn recuperar_transacao_pendente_com_hook(
        &self,
        falha: PontoFalhaInjetado,
    ) -> Result<bool, ErroManifesto> {
        let tmp_journal = self.journal_tmp_path();
        if tmp_journal.exists() {
            let _ = fs::remove_file(&tmp_journal);
        }
        let jpath = self.journal_path();
        if !jpath.exists() {
            return Ok(false);
        }

        let raw = fs::read_to_string(&jpath).map_err(|origem| ErroManifesto::Io {
            caminho: jpath.clone(),
            origem,
        })?;
        let mut journal: JournalTransacao = match serde_json::from_str(&raw) {
            Ok(j) => j,
            Err(_) => {
                // Journal truncado antes de completar escrita inicial: nenhum destino foi modificado.
                fs::remove_file(&jpath).map_err(|origem| ErroManifesto::Io {
                    caminho: jpath.clone(),
                    origem,
                })?;
                sync_dir(&self.diretorio);
                return Ok(true);
            }
        };

        match journal.state {
            EstadoJournal::Preparing => {
                // Nenhum target_path foi alterado em Preparing: limpar apenas staging e journal.
                limpar_staging_journal(&journal)?;
                remover_se_existir(&jpath)?;
                sync_dir(&self.diretorio);
            }
            EstadoJournal::Prepared | EstadoJournal::RollingBack => {
                if journal.state == EstadoJournal::Prepared {
                    journal.state = EstadoJournal::RollingBack;
                    self.gravar_journal_atomico(&journal)?;
                }
                executar_rollback_idempotente(&self.diretorio, &journal, falha)?;
                limpar_staging_journal(&journal)?;
                remover_se_existir(&jpath)?;
                sync_dir(&self.diretorio);
            }
            EstadoJournal::Committed => {
                // Todos os commits terminaram; limpar apenas staging residual e journal.
                limpar_staging_journal(&journal)?;
                remover_se_existir(&jpath)?;
                sync_dir(&self.diretorio);
            }
        }
        Ok(true)
    }

    fn gravar_journal_atomico(&self, journal: &JournalTransacao) -> Result<(), ErroManifesto> {
        let jpath = self.journal_path();
        let tmp_path = self.journal_tmp_path();
        let bytes = serde_json::to_vec_pretty(journal)?;
        escrever_e_sincronizar(&tmp_path, &bytes)?;
        fs::rename(&tmp_path, &jpath).map_err(|origem| ErroManifesto::Io {
            caminho: jpath,
            origem,
        })?;
        sync_dir(&self.diretorio);
        Ok(())
    }

    /// Gravação atómica individual utilizando a mesma transação com journal.
    pub fn guardar_atomico(&self, manifesto: &ManifestoPacote) -> Result<(), ErroManifesto> {
        let _lock = LockTransacao::adquirir(&self.diretorio)?;
        self.recuperar_transacao_pendente_com_hook(PontoFalhaInjetado::Nenhum)?;
        self.aplicar_transacao(vec![manifesto.clone()], Vec::new(), PontoFalhaInjetado::Nenhum)
    }

    pub fn remover_manifesto(&self, pacote: &str) -> Result<(), ErroManifesto> {
        let _lock = LockTransacao::adquirir(&self.diretorio)?;
        self.recuperar_transacao_pendente_com_hook(PontoFalhaInjetado::Nenhum)?;
        self.aplicar_transacao(
            Vec::new(),
            vec![pacote.to_string()],
            PontoFalhaInjetado::Nenhum,
        )
    }

    fn aplicar_transacao(
        &self,
        a_gravar: Vec<ManifestoPacote>,
        a_remover: Vec<String>,
        falha: PontoFalhaInjetado,
    ) -> Result<(), ErroManifesto> {
        if a_gravar.is_empty() && a_remover.is_empty() {
            return Ok(());
        }

        fs::create_dir_all(&self.diretorio).map_err(|origem| ErroManifesto::Io {
            caminho: self.diretorio.clone(),
            origem,
        })?;

        let tx_seq = NEXT_TX_SEQ.fetch_add(1, Ordering::Relaxed);
        let tx_id = format!("{}-{tx_seq}", std::process::id());

        // Serializar todos os novos payloads em memória antes de tocar no disco.
        let mut payloads: Vec<(ManifestoPacote, PathBuf, Vec<u8>)> =
            Vec::with_capacity(a_gravar.len());
        let mut seen_names = BTreeSet::new();
        for m in a_gravar {
            if !seen_names.insert(m.pacote.clone()) {
                continue;
            }
            let target = self.caminho_manifesto(&m.pacote)?;
            let bytes = serde_json::to_vec_pretty(&m)?;
            payloads.push((m, target, bytes));
        }

        let mut removidos_paths: Vec<(String, PathBuf)> = Vec::with_capacity(a_remover.len());
        for nome in a_remover {
            if seen_names.contains(&nome) || !seen_names.insert(nome.clone()) {
                continue;
            }
            let target = self.caminho_manifesto(&nome)?;
            if target.exists() {
                removidos_paths.push((nome, target));
            }
        }

        if payloads.is_empty() && removidos_paths.is_empty() {
            return Ok(());
        }

        let mut entries_journal = Vec::with_capacity(payloads.len() + removidos_paths.len());
        for (m, target, _) in &payloads {
            let new_path = self
                .diretorio
                .join(format!(".pkgui.tx.{tx_id}.{}.new", m.pacote));
            let bak_path = self
                .diretorio
                .join(format!(".pkgui.tx.{tx_id}.{}.bak", m.pacote));
            entries_journal.push(EntradaJournal {
                pacote: m.pacote.clone(),
                kind: TipoOpJournal::Write,
                target_path: target.clone(),
                new_path: Some(new_path),
                bak_path,
                existed_before: target.exists(),
            });
        }
        for (nome, target) in &removidos_paths {
            let bak_path = self.diretorio.join(format!(".pkgui.tx.{tx_id}.{nome}.bak"));
            entries_journal.push(EntradaJournal {
                pacote: nome.clone(),
                kind: TipoOpJournal::Delete,
                target_path: target.clone(),
                new_path: None,
                bak_path,
                existed_before: true,
            });
        }

        // 1. Criar o journal em estado Preparing ANTES de criar qualquer ficheiro staging (.new / .bak).
        let mut journal = JournalTransacao {
            tx_id,
            state: EstadoJournal::Preparing,
            entries: entries_journal,
        };
        self.gravar_journal_atomico(&journal)?;

        if falha == PontoFalhaInjetado::DurantePreparingAntesStaging {
            let _ = limpar_staging_journal(&journal);
            let _ = remover_se_existir(&self.journal_path());
            sync_dir(&self.diretorio);
            return Err(erro_simulado(
                self.journal_path(),
                "Falha injetada em Preparing antes do staging",
            ));
        }

        // 2. Fase de staging (.bak dos originais e .new dos novos payloads) sob proteção do journal Preparing.
        let staging_res: Result<(), ErroManifesto> = (|| {
            for (idx, entry) in journal.entries.iter().enumerate() {
                if entry.existed_before {
                    let orig_bytes =
                        fs::read(&entry.target_path).map_err(|origem| ErroManifesto::Io {
                            caminho: entry.target_path.clone(),
                            origem,
                        })?;
                    escrever_e_sincronizar(&entry.bak_path, &orig_bytes)?;
                }

                if entry.kind == TipoOpJournal::Write {
                    if falha == PontoFalhaInjetado::DuranteStagingEscritaSegundoFicheiro && idx >= 1
                    {
                        return Err(erro_simulado(
                            entry.new_path.clone().unwrap_or_default(),
                            "Falha simulada ao gravar ficheiro staging .new",
                        ));
                    }
                    if let (Some(new_path), Some((_, _, bytes))) = (
                        &entry.new_path,
                        payloads.iter().find(|(m, _, _)| m.pacote == entry.pacote),
                    ) {
                        escrever_e_sincronizar(new_path, bytes)?;
                    }
                }
            }
            if falha == PontoFalhaInjetado::AntesDeMarcarPrepared {
                return Err(erro_simulado(
                    self.journal_path(),
                    "Falha simulada antes da transição para Prepared",
                ));
            }
            Ok(())
        })();

        if let Err(err) = staging_res {
            let _ = limpar_staging_journal(&journal);
            let _ = remover_se_existir(&self.journal_path());
            sync_dir(&self.diretorio);
            return Err(err);
        }

        // 3. Transição atómica para Prepared antes de executar renames/remoções nos destinos finais.
        journal.state = EstadoJournal::Prepared;
        self.gravar_journal_atomico(&journal)?;

        // 4. Aplicar renames e remoções finais; se falhar a meio, executar rollback idempotente via .bak.
        let commit_res: Result<(), ErroManifesto> = (|| {
            for (idx, entry) in journal.entries.iter().enumerate() {
                if falha == PontoFalhaInjetado::NoSegundoRename && idx >= 1 {
                    return Err(erro_simulado(
                        entry.target_path.clone(),
                        "Falha simulada durante rename",
                    ));
                }
                match entry.kind {
                    TipoOpJournal::Write => {
                        let Some(new_path) = &entry.new_path else {
                            continue;
                        };
                        fs::rename(new_path, &entry.target_path).map_err(|origem| {
                            ErroManifesto::Io {
                                caminho: entry.target_path.clone(),
                                origem,
                            }
                        })?;
                    }
                    TipoOpJournal::Delete => {
                        remover_se_existir(&entry.target_path)?;
                    }
                }
            }
            sync_dir(&self.diretorio);
            Ok(())
        })();

        if let Err(err) = commit_res {
            journal.state = EstadoJournal::RollingBack;
            let _ = self.gravar_journal_atomico(&journal);
            if executar_rollback_idempotente(&self.diretorio, &journal, PontoFalhaInjetado::Nenhum)
                .is_ok()
            {
                let _ = limpar_staging_journal(&journal);
                let _ = remover_se_existir(&self.journal_path());
                sync_dir(&self.diretorio);
            }
            return Err(err);
        }

        // 5. Commit concluído: registar Committed e limpar apenas backups e journal.
        journal.state = EstadoJournal::Committed;
        self.gravar_journal_atomico(&journal)?;
        limpar_staging_journal(&journal)?;
        remover_se_existir(&self.journal_path())?;
        sync_dir(&self.diretorio);
        Ok(())
    }

    /// Calcula (e se `aplicar == true`, aplica transacionalmente) a reconciliação global de um lote
    /// de remoções e instalações/substituições/reinstalações/atualizações.
    pub fn reconciliar_lote(
        &self,
        pacotes_removidos: &[String],
        atualizacoes: Vec<OperacaoPacoteLote>,
        aplicar: bool,
    ) -> Result<PlanoLote, ErroManifesto> {
        self.reconciliar_lote_com_falha(
            pacotes_removidos,
            atualizacoes,
            aplicar,
            PontoFalhaInjetado::Nenhum,
        )
    }

    fn reconciliar_lote_com_falha(
        &self,
        pacotes_removidos: &[String],
        atualizacoes: Vec<OperacaoPacoteLote>,
        aplicar: bool,
        falha: PontoFalhaInjetado,
    ) -> Result<PlanoLote, ErroManifesto> {
        // Modo Simulação (`aplicar == false`): estritamente somente-leitura, sem lock nem ficheiros temporários.
        let _lock = if aplicar {
            let lock = LockTransacao::adquirir(&self.diretorio)?;
            self.recuperar_transacao_pendente_com_hook(PontoFalhaInjetado::Nenhum)?;
            Some(lock)
        } else {
            None
        };

        let antes = self.carregar_todos_somente_leitura()?;
        let agora = Utc::now();

        let rem_set: BTreeSet<String> = pacotes_removidos.iter().cloned().collect();
        let mut plano_removidos = Vec::new();
        for nome in &rem_set {
            if let Some(alvo) = antes.get(nome) {
                plano_removidos.push(PlanoRemocao {
                    pacote: nome.clone(),
                    remover_novos: alvo.novos.clone(),
                    preservar_partilhados: alvo.partilhados.clone(),
                    despromover_para_novos: Vec::new(),
                    home_manual: Vec::new(),
                });
            }
        }

        // 1. Construir estado alvo de recursos por pacote após remoções e substituições/atualizações.
        #[derive(Clone)]
        struct SpecPacote {
            versao: String,
            origem_ports: String,
            instalado_em: DateTime<Utc>,
            home_configs: Vec<String>,
            recursos: Vec<(PathBuf, TipoRecurso)>,
            foi_alvo_atualizacao: bool,
        }

        let mut working: BTreeMap<String, SpecPacote> = BTreeMap::new();
        for (nome, man) in &antes {
            if rem_set.contains(nome) {
                continue;
            }
            let recursos = man
                .todos_recursos()
                .filter(|r| !r.referenced_by.is_empty() && r.referenced_by.contains(nome))
                .map(|r| (r.caminho.clone(), r.natureza.clone()))
                .collect();
            working.insert(
                nome.clone(),
                SpecPacote {
                    versao: man.versao.clone(),
                    origem_ports: man.origem_ports.clone(),
                    instalado_em: man.instalado_em,
                    home_configs: man.home_configs.clone(),
                    recursos,
                    foi_alvo_atualizacao: false,
                },
            );
        }

        let mut ordem_atualizacoes = Vec::new();
        for op in atualizacoes {
            if rem_set.contains(&op.pacote) {
                continue;
            }
            let anterior = antes.get(&op.pacote);
            let instalado_em = anterior.map(|m| m.instalado_em).unwrap_or(agora);
            let home_configs = match op.politica_home {
                PoliticaHome::PreservarEFundir => fundir_home_configs(
                    anterior.map(|m| m.home_configs.as_slice()).unwrap_or(&[]),
                    &op.home_configs,
                ),
                PoliticaHome::Substituir => fundir_home_configs(&[], &op.home_configs),
            };
            let recursos = deduplicar_candidatos(op.candidatos);
            working.insert(
                op.pacote.clone(),
                SpecPacote {
                    versao: op.versao,
                    origem_ports: op.origem_ports,
                    instalado_em,
                    home_configs,
                    recursos,
                    foi_alvo_atualizacao: true,
                },
            );
            if !ordem_atualizacoes.contains(&op.pacote) {
                ordem_atualizacoes.push(op.pacote);
            }
        }

        // 2. Calcular propriedade dos ficheiros GLOBALMENTE entre todos os pacotes sobreviventes.
        let mut owners_by_path: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
        for (nome, spec) in &working {
            for (caminho, _) in &spec.recursos {
                owners_by_path
                    .entry(caminho.clone())
                    .or_default()
                    .insert(nome.clone());
            }
        }

        // 3. Reconstruir manifestos finais com classificação NOVOS vs PARTILHADOS e detetar alterações reais.
        let mut depois: BTreeMap<String, ManifestoPacote> = BTreeMap::new();
        let mut a_gravar: Vec<ManifestoPacote> = Vec::new();
        let mut manifestos_gravados_nomes: Vec<String> = Vec::new();
        let mut despromovidos_global: Vec<(PathBuf, String)> = Vec::new();
        let mut obsoletos_removidos: Vec<(String, PathBuf)> = Vec::new();

        for (nome, spec) in &working {
            let mut novos = Vec::new();
            let mut partilhados = Vec::new();

            for (caminho, natureza) in &spec.recursos {
                let Some(refs) = owners_by_path.get(caminho) else {
                    continue;
                };
                if refs.is_empty() || !refs.contains(nome) {
                    continue;
                }
                let estado = if refs.len() > 1 {
                    EstadoRecurso::Partilhados
                } else {
                    EstadoRecurso::Novos
                };
                let entrada = EntradaRecurso {
                    caminho: caminho.clone(),
                    natureza: natureza.clone(),
                    estado,
                    referenced_by: refs.clone(),
                    area_critica: classificar_area_critica(caminho),
                };
                if estado == EstadoRecurso::Partilhados {
                    partilhados.push(entrada);
                } else {
                    novos.push(entrada);
                }
            }
            novos.sort_by(|a, b| a.caminho.cmp(&b.caminho));
            partilhados.sort_by(|a, b| a.caminho.cmp(&b.caminho));

            let prev = antes.get(nome);
            if let Some(prev_man) = prev {
                for r in &prev_man.partilhados {
                    if novos.iter().any(|n| n.caminho == r.caminho) {
                        despromovidos_global.push((r.caminho.clone(), nome.clone()));
                    } else if let Some(refs) = owners_by_path.get(&r.caminho) {
                        if refs.is_empty() {
                            obsoletos_removidos.push((nome.clone(), r.caminho.clone()));
                        }
                    } else if !spec.foi_alvo_atualizacao {
                        obsoletos_removidos.push((nome.clone(), r.caminho.clone()));
                    }
                }
                for r in &prev_man.novos {
                    if !spec.foi_alvo_atualizacao && !owners_by_path.contains_key(&r.caminho) {
                        obsoletos_removidos.push((nome.clone(), r.caminho.clone()));
                    }
                }
            }

            let mudou_conteudo = match prev {
                None => true,
                Some(p) => {
                    p.versao != spec.versao
                        || p.origem_ports != spec.origem_ports
                        || p.home_configs != spec.home_configs
                        || p.novos != novos
                        || p.partilhados != partilhados
                }
            };

            let atualizado_em = if mudou_conteudo || spec.foi_alvo_atualizacao {
                agora
            } else {
                prev.map(|p| p.atualizado_em).unwrap_or(agora)
            };

            let novo_man = ManifestoPacote {
                pacote: nome.clone(),
                versao: spec.versao.clone(),
                origem_ports: spec.origem_ports.clone(),
                instalado_em: spec.instalado_em,
                atualizado_em,
                novos,
                partilhados,
                home_configs: spec.home_configs.clone(),
            };

            if mudou_conteudo || spec.foi_alvo_atualizacao {
                a_gravar.push(novo_man.clone());
                manifestos_gravados_nomes.push(nome.clone());
            }
            depois.insert(nome.clone(), novo_man);
        }

        // Preencher despromover_para_novos em cada PlanoRemocao para feedback na UI/CLI.
        for plano_r in &mut plano_removidos {
            for r in &plano_r.preservar_partilhados {
                if let Some((c, dono)) = despromovidos_global
                    .iter()
                    .find(|(cam, _)| *cam == r.caminho)
                {
                    plano_r
                        .despromover_para_novos
                        .push((c.clone(), dono.clone()));
                }
            }
        }

        // Construir PlanoInstalacao por pacote atualizado/instalado.
        let mut plano_atualizados = Vec::with_capacity(ordem_atualizacoes.len());
        for nome in &ordem_atualizacoes {
            let Some(man_novo) = depois.get(nome) else {
                continue;
            };
            let promovidos_a_partilhados = man_novo
                .partilhados
                .iter()
                .map(|e| {
                    let outros: Vec<String> = e
                        .referenced_by
                        .iter()
                        .filter(|owner| *owner != nome)
                        .cloned()
                        .collect();
                    (e.clone(), outros)
                })
                .collect();

            let recursos_removidos = if let Some(man_ant) = antes.get(nome) {
                let novos_caminhos: BTreeSet<&PathBuf> =
                    man_novo.todos_recursos().map(|r| &r.caminho).collect();
                man_ant
                    .todos_recursos()
                    .filter(|r| !novos_caminhos.contains(&r.caminho))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };

            plano_atualizados.push(PlanoInstalacao {
                pacote: man_novo.pacote.clone(),
                versao: man_novo.versao.clone(),
                criados_como_novos: man_novo.novos.clone(),
                promovidos_a_partilhados,
                recursos_removidos,
                despromovidos_para_novos: despromovidos_global.clone(),
                entradas_obsoletas_removidas: obsoletos_removidos.clone(),
                home_configs: man_novo.home_configs.clone(),
            });
        }

        let a_remover_existentes: Vec<String> = rem_set
            .into_iter()
            .filter(|nome| antes.contains_key(nome))
            .collect();

        if aplicar {
            self.aplicar_transacao(a_gravar, a_remover_existentes.clone(), falha)?;
        }

        Ok(PlanoLote {
            instalados_ou_atualizados: plano_atualizados,
            removidos: plano_removidos,
            manifestos_gravados: manifestos_gravados_nomes,
            manifestos_removidos: a_remover_existentes,
            despromovidos_global,
            obsoletos_removidos,
        })
    }

    /// Calcula o impacto de uma instalação ou substituição preservando `$HOME` existentes;
    /// se `aplicar == true`, reconcilia e persiste tudo via WAL transacional.
    pub fn processar_instalacao(
        &self,
        pacote: &str,
        versao: &str,
        origem_ports: &str,
        candidatos: Vec<RecursoCandidato>,
        home_configs: Vec<String>,
        aplicar: bool,
    ) -> Result<PlanoInstalacao, ErroManifesto> {
        self.processar_instalacao_com_politica(
            pacote,
            versao,
            origem_ports,
            candidatos,
            home_configs,
            PoliticaHome::PreservarEFundir,
            aplicar,
        )
    }

    pub fn processar_instalacao_com_politica(
        &self,
        pacote: &str,
        versao: &str,
        origem_ports: &str,
        candidatos: Vec<RecursoCandidato>,
        home_configs: Vec<String>,
        politica_home: PoliticaHome,
        aplicar: bool,
    ) -> Result<PlanoInstalacao, ErroManifesto> {
        let mut lote = self.reconciliar_lote(
            &[],
            vec![OperacaoPacoteLote {
                pacote: pacote.to_string(),
                versao: versao.to_string(),
                origem_ports: origem_ports.to_string(),
                candidatos,
                home_configs,
                politica_home,
            }],
            aplicar,
        )?;
        Ok(lote.instalados_ou_atualizados.remove(0))
    }

    /// Planeia e opcionalmente reconcilia os manifestos após remoção de `pacote`.
    pub fn processar_remocao(
        &self,
        pacote: &str,
        home_encontrados: Vec<PathBuf>,
        aplicar: bool,
    ) -> Result<PlanoRemocao, ErroManifesto> {
        let todos = if aplicar {
            self.carregar_todos()?
        } else {
            self.carregar_todos_somente_leitura()?
        };
        if !todos.contains_key(pacote) {
            return Err(ErroManifesto::PacoteNaoEncontrado(pacote.to_string()));
        }
        let mut lote = self.reconciliar_lote(&[pacote.to_string()], Vec::new(), aplicar)?;
        let mut plano = lote
            .removidos
            .pop()
            .ok_or_else(|| ErroManifesto::PacoteNaoEncontrado(pacote.to_string()))?;
        plano.home_manual = home_encontrados;
        Ok(plano)
    }

    /// Planeia e opcionalmente reconcilia a remoção conjunta de múltiplos pacotes (ex.: cascata ou órfãos).
    pub fn processar_remocao_lote(
        &self,
        pacotes: &[String],
        aplicar: bool,
    ) -> Result<PlanoLote, ErroManifesto> {
        self.reconciliar_lote(pacotes, Vec::new(), aplicar)
    }
}

fn is_manifest_json_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    !name.starts_with('.') && path.extension().and_then(|e| e.to_str()) == Some("json")
}

fn deduplicar_candidatos(candidatos: Vec<RecursoCandidato>) -> Vec<(PathBuf, TipoRecurso)> {
    let mut por_caminho: BTreeMap<PathBuf, TipoRecurso> = BTreeMap::new();
    for c in candidatos {
        por_caminho.insert(c.caminho, c.natureza);
    }
    por_caminho.into_iter().collect()
}

fn fundir_home_configs(existentes: &[String], novos: &[String]) -> Vec<String> {
    let mut resultado = Vec::new();
    let mut vistos = BTreeSet::new();
    for item in existentes.iter().chain(novos.iter()) {
        let limpo = item.trim();
        if !limpo.is_empty() && vistos.insert(limpo.to_string()) {
            resultado.push(limpo.to_string());
        }
    }
    resultado
}

fn escrever_e_sincronizar(caminho: &Path, bytes: &[u8]) -> Result<(), ErroManifesto> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(caminho)
        .map_err(|origem| ErroManifesto::Io {
            caminho: caminho.to_path_buf(),
            origem,
        })?;
    file.write_all(bytes).map_err(|origem| ErroManifesto::Io {
        caminho: caminho.to_path_buf(),
        origem,
    })?;
    file.sync_all().map_err(|origem| ErroManifesto::Io {
        caminho: caminho.to_path_buf(),
        origem,
    })?;
    Ok(())
}

fn remover_se_existir(caminho: &Path) -> Result<(), ErroManifesto> {
    if caminho.exists() {
        fs::remove_file(caminho).map_err(|origem| ErroManifesto::Io {
            caminho: caminho.to_path_buf(),
            origem,
        })?;
    }
    Ok(())
}

fn limpar_staging_journal(journal: &JournalTransacao) -> Result<(), ErroManifesto> {
    for entry in &journal.entries {
        if let Some(new_path) = &entry.new_path {
            remover_se_existir(new_path)?;
        }
        let rollback_tmp = entry
            .target_path
            .with_extension(format!("rollback.{}.tmp", journal.tx_id));
        remover_se_existir(&rollback_tmp)?;
        remover_se_existir(&entry.bak_path)?;
    }
    Ok(())
}

/// Restaura idempotentemente os ficheiros originais mantendo os `.bak` intactos até TODOS
/// os destinos serem restaurados e validados com `sync_dir`.
fn executar_rollback_idempotente(
    diretorio: &Path,
    journal: &JournalTransacao,
    falha: PontoFalhaInjetado,
) -> Result<(), ErroManifesto> {
    for (idx, entry) in journal.entries.iter().enumerate() {
        if falha == PontoFalhaInjetado::DuranteRollbackNoSegundoRestauro && idx >= 1 {
            return Err(erro_simulado(
                entry.target_path.clone(),
                "Falha simulada a meio do rollback",
            ));
        }
        if entry.existed_before {
            if entry.bak_path.exists() {
                let bytes = fs::read(&entry.bak_path).map_err(|origem| ErroManifesto::Io {
                    caminho: entry.bak_path.clone(),
                    origem,
                })?;
                // Valida integridade JSON do backup antes de restaurar sobre o destino.
                let _: ManifestoPacote = serde_json::from_slice(&bytes)?;
                let rollback_tmp = diretorio.join(format!(
                    ".pkgui.rollback.{}.{}.tmp",
                    journal.tx_id, entry.pacote
                ));
                escrever_e_sincronizar(&rollback_tmp, &bytes)?;
                fs::rename(&rollback_tmp, &entry.target_path).map_err(|origem| {
                    ErroManifesto::Io {
                        caminho: entry.target_path.clone(),
                        origem,
                    }
                })?;
            }
        } else {
            remover_se_existir(&entry.target_path)?;
        }
    }
    sync_dir(diretorio);
    Ok(())
}

fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

fn erro_simulado(caminho: PathBuf, msg: &str) -> ErroManifesto {
    ErroManifesto::Io {
        caminho,
        origem: std::io::Error::new(std::io::ErrorKind::Other, msg),
    }
}

fn classificar_area_critica(caminho: &Path) -> Option<String> {
    let s = caminho.to_string_lossy();
    if s.starts_with("/usr/local/lib") || s.starts_with("/lib") {
        Some("lib".to_string())
    } else if s.starts_with("/usr/local/share") {
        Some("share".to_string())
    } else if s.starts_with("/usr/local/etc") {
        Some("etc".to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_repo_dir(tag: &str) -> PathBuf {
        let seq = NEXT_TX_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pkgui-manifest-test-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cand(p: &str) -> RecursoCandidato {
        RecursoCandidato {
            caminho: PathBuf::from(p),
            natureza: TipoRecurso::Ficheiro,
        }
    }

    #[test]
    fn substituicao_sem_alteracoes_nos_ficheiros_atualiza_versao_e_data_preservando_instalado_em() {
        let dir = temp_repo_dir("same-files");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "curl",
            "8.10.1",
            "ftp/curl",
            vec![cand("/usr/local/bin/curl"), cand("/usr/local/lib/libcurl.so.4")],
            vec![".curlrc".into()],
            true,
        )
        .unwrap();
        let antes = repo.carregar_todos().unwrap()["curl"].clone();

        repo.processar_instalacao(
            "curl",
            "8.11.0",
            "ftp/curl",
            vec![cand("/usr/local/bin/curl"), cand("/usr/local/lib/libcurl.so.4")],
            vec![],
            true,
        )
        .unwrap();
        let depois = repo.carregar_todos().unwrap()["curl"].clone();

        assert_eq!(depois.versao, "8.11.0");
        assert_eq!(depois.instalado_em, antes.instalado_em);
        assert!(depois.atualizado_em >= antes.atualizado_em);
        assert_eq!(depois.novos.len(), 2);
        assert_eq!(depois.home_configs, vec![".curlrc"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn substituicao_introduz_novos_e_remove_antigos_sem_referencias_obsoletas() {
        let dir = temp_repo_dir("add-remove");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "app",
            "1.0",
            "misc/app",
            vec![cand("/usr/local/bin/app"), cand("/usr/local/bin/old-tool")],
            vec![],
            true,
        )
        .unwrap();

        let plano = repo
            .processar_instalacao(
                "app",
                "2.0",
                "misc/app",
                vec![cand("/usr/local/bin/app"), cand("/usr/local/bin/new-tool")],
                vec![],
                true,
            )
            .unwrap();

        assert_eq!(plano.recursos_removidos.len(), 1);
        assert_eq!(
            plano.recursos_removidos[0].caminho,
            PathBuf::from("/usr/local/bin/old-tool")
        );
        let man = &repo.carregar_todos().unwrap()["app"];
        let caminhos: Vec<_> = man.todos_recursos().map(|r| r.caminho.to_str().unwrap()).collect();
        assert_eq!(caminhos, vec!["/usr/local/bin/app", "/usr/local/bin/new-tool"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn substituicao_transita_novos_para_partilhados_e_partilhados_para_novos() {
        let dir = temp_repo_dir("transitions");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "pkgA",
            "1.0",
            "misc/pkga",
            vec![cand("/usr/local/lib/libshared_old.so"), cand("/usr/local/bin/a")],
            vec![],
            true,
        )
        .unwrap();
        repo.processar_instalacao(
            "pkgB",
            "1.0",
            "misc/pkgb",
            vec![cand("/usr/local/lib/libshared_old.so"), cand("/usr/local/lib/libb_only.so")],
            vec![],
            true,
        )
        .unwrap();

        // Antes da substituição: libshared_old.so está PARTILHADO entre pkgA e pkgB; libb_only.so é NOVO em pkgB.
        let antes = repo.carregar_todos().unwrap();
        assert_eq!(antes["pkgB"].partilhados.len(), 1);
        assert_eq!(antes["pkgB"].novos.len(), 1);

        // pkgA v2.0 larga libshared_old.so e passa a usar libb_only.so.
        repo.processar_instalacao(
            "pkgA",
            "2.0",
            "misc/pkga",
            vec![cand("/usr/local/lib/libb_only.so"), cand("/usr/local/bin/a")],
            vec![],
            true,
        )
        .unwrap();

        let depois = repo.carregar_todos().unwrap();
        // Em pkgB: libshared_old.so volta a NOVOS (só pkgB), libb_only.so passa a PARTILHADOS (pkgA + pkgB).
        assert_eq!(depois["pkgB"].novos.len(), 1);
        assert_eq!(
            depois["pkgB"].novos[0].caminho,
            PathBuf::from("/usr/local/lib/libshared_old.so")
        );
        assert_eq!(depois["pkgB"].novos[0].referenced_by, BTreeSet::from(["pkgB".into()]));

        assert_eq!(depois["pkgB"].partilhados.len(), 1);
        assert_eq!(
            depois["pkgB"].partilhados[0].caminho,
            PathBuf::from("/usr/local/lib/libb_only.so")
        );
        assert_eq!(
            depois["pkgB"].partilhados[0].referenced_by,
            BTreeSet::from(["pkgA".into(), "pkgB".into()])
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn calculo_global_preserva_partilhados_quando_tres_pacotes_partilham_e_um_atualiza() {
        let dir = temp_repo_dir("three-owners");
        let repo = RepositorioManifestos::new(&dir);

        for p in ["p1", "p2", "p3"] {
            repo.processar_instalacao(
                p,
                "1.0",
                &format!("misc/{p}"),
                vec![cand("/usr/local/lib/libtri.so")],
                vec![],
                true,
            )
            .unwrap();
        }

        // p1 v2.0 deixa de usar libtri.so, mas p2 e p3 continuam a utilizá-lo -> deve manter-se PARTILHADO entre p2 e p3!
        repo.processar_instalacao(
            "p1",
            "2.0",
            "misc/p1",
            vec![cand("/usr/local/bin/p1")],
            vec![],
            true,
        )
        .unwrap();

        let todos = repo.carregar_todos().unwrap();
        for p in ["p2", "p3"] {
            assert_eq!(todos[p].partilhados.len(), 1);
            assert_eq!(
                todos[p].partilhados[0].referenced_by,
                BTreeSet::from(["p2".into(), "p3".into()])
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recursos_antigos_sem_outros_proprietarios_e_obsoletos_sao_eliminados() {
        let dir = temp_repo_dir("zero-owners");
        let repo = RepositorioManifestos::new(&dir);

        // Cria manualmente um manifesto de pkgB com uma entrada corrompida/obsoleta de 0 donos + outra partilhada.
        let agora = Utc::now();
        repo.guardar_atomico(&ManifestoPacote {
            pacote: "pkgB".into(),
            versao: "1.0".into(),
            origem_ports: "misc/pkgb".into(),
            instalado_em: agora,
            atualizado_em: agora,
            novos: vec![EntradaRecurso {
                caminho: PathBuf::from("/usr/local/bin/fantasma"),
                natureza: TipoRecurso::Ficheiro,
                estado: EstadoRecurso::Novos,
                referenced_by: BTreeSet::new(), // 0 proprietários!
                area_critica: None,
            }],
            partilhados: vec![EntradaRecurso {
                caminho: PathBuf::from("/usr/local/bin/b"),
                natureza: TipoRecurso::Ficheiro,
                estado: EstadoRecurso::Partilhados,
                referenced_by: BTreeSet::from(["pkgB".into(), "pkgA".into()]),
                area_critica: None,
            }],
            home_configs: vec![],
        })
        .unwrap();

        repo.processar_instalacao(
            "pkgA",
            "1.0",
            "misc/pkga",
            vec![cand("/usr/local/bin/a"), cand("/usr/local/bin/b")],
            vec![],
            true,
        )
        .unwrap();

        // pkgA atualiza deixando de referenciar /usr/local/bin/b
        let plano = repo
            .processar_instalacao(
                "pkgA",
                "2.0",
                "misc/pkga",
                vec![cand("/usr/local/bin/a")],
                vec![],
                true,
            )
            .unwrap();

        assert!(plano
            .despromovidos_para_novos
            .iter()
            .any(|(c, d)| *c == PathBuf::from("/usr/local/bin/b") && d == "pkgB"));

        let todos = repo.carregar_todos().unwrap();
        assert!(!todos["pkgA"]
            .todos_recursos()
            .any(|r| r.caminho == PathBuf::from("/usr/local/bin/b")));
        // Entrada sem dono (/usr/local/bin/fantasma) não existe em lado nenhum.
        assert!(!todos["pkgB"]
            .todos_recursos()
            .any(|r| r.caminho == PathBuf::from("/usr/local/bin/fantasma")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserva_ficheiros_de_outros_pacotes_e_timestamps_nao_afetados() {
        let dir = temp_repo_dir("preserve-others");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "unrelated",
            "3.1",
            "misc/unrelated",
            vec![cand("/usr/local/bin/unrelated")],
            vec![".unrelated".into()],
            true,
        )
        .unwrap();
        let unrelated_antes = repo.carregar_todos().unwrap()["unrelated"].clone();

        repo.processar_instalacao(
            "target",
            "1.0",
            "misc/target",
            vec![cand("/usr/local/bin/target")],
            vec![],
            true,
        )
        .unwrap();
        repo.processar_instalacao(
            "target",
            "2.0",
            "misc/target",
            vec![cand("/usr/local/bin/target2")],
            vec![],
            true,
        )
        .unwrap();

        let unrelated_depois = repo.carregar_todos().unwrap()["unrelated"].clone();
        assert_eq!(unrelated_depois, unrelated_antes);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserva_configuracoes_home_na_substituicao_salvo_substituicao_explicita() {
        let dir = temp_repo_dir("preserve-home");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "neovim",
            "0.10.0",
            "editors/neovim",
            vec![cand("/usr/local/bin/nvim")],
            vec![".config/nvim".into(), ".local/share/nvim".into()],
            true,
        )
        .unwrap();

        // Reinstalação / upgrade sem passar home_configs preserva os existentes e acrescenta novos sem duplicar.
        repo.processar_instalacao(
            "neovim",
            "0.10.2",
            "editors/neovim",
            vec![cand("/usr/local/bin/nvim")],
            vec![".config/nvim".into(), ".cache/nvim".into()],
            true,
        )
        .unwrap();
        let man = &repo.carregar_todos().unwrap()["neovim"];
        assert_eq!(
            man.home_configs,
            vec![".config/nvim", ".local/share/nvim", ".cache/nvim"]
        );

        // Indicação explícita com PoliticaHome::Substituir substitui.
        repo.processar_instalacao_com_politica(
            "neovim",
            "0.11.0",
            "editors/neovim",
            vec![cand("/usr/local/bin/nvim")],
            vec![".config/nvim-novo".into()],
            PoliticaHome::Substituir,
            true,
        )
        .unwrap();
        let man_subst = &repo.carregar_todos().unwrap()["neovim"];
        assert_eq!(man_subst.home_configs, vec![".config/nvim-novo"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn falhas_em_staging_ou_no_segundo_rename_mantem_manifestos_consistentes_sem_residuos() {
        let dir = temp_repo_dir("tx-failures");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "pkgB",
            "1.0",
            "misc/pkgb",
            vec![cand("/usr/local/lib/libcommon.so")],
            vec![],
            true,
        )
        .unwrap();
        repo.processar_instalacao(
            "pkgA",
            "1.0",
            "misc/pkga",
            vec![cand("/usr/local/bin/a"), cand("/usr/local/lib/libcommon.so")],
            vec![],
            true,
        )
        .unwrap();

        let antes = repo.carregar_todos().unwrap();

        // 1. Falha durante staging (.new do 2.º ficheiro)
        let err_staging = repo.reconciliar_lote_com_falha(
            &[],
            vec![OperacaoPacoteLote {
                pacote: "pkgA".into(),
                versao: "2.0".into(),
                origem_ports: "misc/pkga".into(),
                candidatos: vec![cand("/usr/local/bin/a")],
                home_configs: vec![],
                politica_home: PoliticaHome::PreservarEFundir,
            }],
            true,
            PontoFalhaInjetado::DuranteStagingEscritaSegundoFicheiro,
        );
        assert!(err_staging.is_err());
        assert_eq!(repo.carregar_todos().unwrap(), antes);
        assert!(!repo.journal_path().exists());

        // 2. Falha a meio dos rename (1.º rename já ocorreu, 2.º rename falha!)
        let err_rename = repo.reconciliar_lote_com_falha(
            &[],
            vec![OperacaoPacoteLote {
                pacote: "pkgA".into(),
                versao: "2.0".into(),
                origem_ports: "misc/pkga".into(),
                candidatos: vec![cand("/usr/local/bin/a")],
                home_configs: vec![],
                politica_home: PoliticaHome::PreservarEFundir,
            }],
            true,
            PontoFalhaInjetado::NoSegundoRename,
        );
        assert!(err_rename.is_err());
        assert_eq!(repo.carregar_todos().unwrap(), antes);
        assert!(!repo.journal_path().exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recuperacao_idempotente_de_journal_preparing_prepared_e_rollingback_interrompido() {
        let dir = temp_repo_dir("wal-recovery");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "pkgA",
            "1.0",
            "misc/pkga",
            vec![cand("/usr/local/bin/a")],
            vec![],
            true,
        )
        .unwrap();
        repo.processar_instalacao(
            "pkgB",
            "1.0",
            "misc/pkgb",
            vec![cand("/usr/local/bin/b")],
            vec![],
            true,
        )
        .unwrap();
        let orig = repo.carregar_todos().unwrap();

        // A) Simular crash durante Preparing com staging órfão deixado em disco
        let orphan_new = dir.join(".pkgui.tx.crash1.pkgA.new");
        let orphan_bak = dir.join(".pkgui.tx.crash1.pkgA.bak");
        escrever_e_sincronizar(&orphan_new, b"{corrupt").unwrap();
        escrever_e_sincronizar(&orphan_bak, &fs::read(dir.join("pkgA.json")).unwrap()).unwrap();
        let j_prep = JournalTransacao {
            tx_id: "crash1".into(),
            state: EstadoJournal::Preparing,
            entries: vec![EntradaJournal {
                pacote: "pkgA".into(),
                kind: TipoOpJournal::Write,
                target_path: dir.join("pkgA.json"),
                new_path: Some(orphan_new.clone()),
                bak_path: orphan_bak.clone(),
                existed_before: true,
            }],
        };
        repo.gravar_journal_atomico(&j_prep).unwrap();
        assert_eq!(repo.carregar_todos().unwrap(), orig);
        assert!(!orphan_new.exists());
        assert!(!orphan_bak.exists());
        assert!(!repo.journal_path().exists());

        // B) Simular crash a meio dos renames em Prepared + interrupção A MEIO do próprio rollback!
        let bak_a = dir.join(".pkgui.tx.crash2.pkgA.bak");
        let bak_b = dir.join(".pkgui.tx.crash2.pkgB.bak");
        escrever_e_sincronizar(&bak_a, &fs::read(dir.join("pkgA.json")).unwrap()).unwrap();
        escrever_e_sincronizar(&bak_b, &fs::read(dir.join("pkgB.json")).unwrap()).unwrap();

        // Corromper/alterar parcialmente destinos simulando que o 1.º rename já tinha alterado pkgA e pkgB
        let mut man_a_mut = orig["pkgA"].clone();
        man_a_mut.versao = "9.9-partial".into();
        escrever_e_sincronizar(&dir.join("pkgA.json"), &serde_json::to_vec(&man_a_mut).unwrap())
            .unwrap();
        let mut man_b_mut = orig["pkgB"].clone();
        man_b_mut.versao = "9.9-partial".into();
        escrever_e_sincronizar(&dir.join("pkgB.json"), &serde_json::to_vec(&man_b_mut).unwrap())
            .unwrap();

        let j_prepared = JournalTransacao {
            tx_id: "crash2".into(),
            state: EstadoJournal::Prepared,
            entries: vec![
                EntradaJournal {
                    pacote: "pkgA".into(),
                    kind: TipoOpJournal::Write,
                    target_path: dir.join("pkgA.json"),
                    new_path: None,
                    bak_path: bak_a.clone(),
                    existed_before: true,
                },
                EntradaJournal {
                    pacote: "pkgB".into(),
                    kind: TipoOpJournal::Write,
                    target_path: dir.join("pkgB.json"),
                    new_path: None,
                    bak_path: bak_b.clone(),
                    existed_before: true,
                },
            ],
        };
        repo.gravar_journal_atomico(&j_prepared).unwrap();

        // 1.ª tentativa de rollback interrompida a meio (antes de restaurar pkgB)
        let err_mid_rb = executar_rollback_idempotente(
            &dir,
            &j_prepared,
            PontoFalhaInjetado::DuranteRollbackNoSegundoRestauro,
        );
        assert!(err_mid_rb.is_err());
        // Os .bak devem permanecer intactos!
        assert!(bak_a.exists());
        assert!(bak_b.exists());

        // Execução seguinte completa o rollback de forma idempotente e limpa o journal!
        assert_eq!(repo.carregar_todos().unwrap(), orig);
        assert!(!bak_a.exists());
        assert!(!bak_b.exists());
        assert!(!repo.journal_path().exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn simulacao_dry_run_nao_altera_sistema_manifestos_nem_cria_temporarios() {
        let dir = temp_repo_dir("dry-run");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "pkgA",
            "1.0",
            "misc/pkga",
            vec![cand("/usr/local/bin/a"), cand("/usr/local/lib/libx.so")],
            vec![".pkga".into()],
            true,
        )
        .unwrap();

        let antes_bytes = fs::read(dir.join("pkgA.json")).unwrap();
        let entradas_antes: BTreeSet<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();

        // Simulação de substituição + remoção: aplicar == false
        let plano = repo
            .reconciliar_lote(
                &[],
                vec![OperacaoPacoteLote {
                    pacote: "pkgA".into(),
                    versao: "2.0".into(),
                    origem_ports: "misc/pkga".into(),
                    candidatos: vec![cand("/usr/local/bin/a2")],
                    home_configs: vec![".pkga2".into()],
                    politica_home: PoliticaHome::PreservarEFundir,
                }],
                false,
            )
            .unwrap();

        assert_eq!(plano.instalados_ou_atualizados[0].versao, "2.0");
        assert_eq!(fs::read(dir.join("pkgA.json")).unwrap(), antes_bytes);
        let entradas_depois: BTreeSet<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entradas_depois, entradas_antes);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upgrade_all_e_remocao_em_cascata_reconciliam_globalmente() {
        let dir = temp_repo_dir("batch-upgrade-cascade");
        let repo = RepositorioManifestos::new(&dir);

        repo.processar_instalacao(
            "base",
            "1.0",
            "devel/base",
            vec![cand("/usr/local/lib/libbase.so")],
            vec![],
            true,
        )
        .unwrap();
        repo.processar_instalacao(
            "dep1",
            "1.0",
            "devel/dep1",
            vec![cand("/usr/local/lib/libbase.so"), cand("/usr/local/bin/dep1")],
            vec![],
            true,
        )
        .unwrap();
        repo.processar_instalacao(
            "dep2",
            "1.0",
            "devel/dep2",
            vec![cand("/usr/local/lib/libbase.so"), cand("/usr/local/bin/dep2")],
            vec![],
            true,
        )
        .unwrap();

        // Upgrade All: base foi substituído por base-ng, dep1 foi atualizado sem libbase.so
        repo.reconciliar_lote(
            &["base".into()],
            vec![
                OperacaoPacoteLote {
                    pacote: "base-ng".into(),
                    versao: "2.0".into(),
                    origem_ports: "devel/base-ng".into(),
                    candidatos: vec![cand("/usr/local/lib/libbase-ng.so")],
                    home_configs: vec![],
                    politica_home: PoliticaHome::PreservarEFundir,
                },
                OperacaoPacoteLote {
                    pacote: "dep1".into(),
                    versao: "1.1".into(),
                    origem_ports: "devel/dep1".into(),
                    candidatos: vec![cand("/usr/local/lib/libbase-ng.so"), cand("/usr/local/bin/dep1")],
                    home_configs: vec![],
                    politica_home: PoliticaHome::PreservarEFundir,
                },
            ],
            true,
        )
        .unwrap();

        let apos_upgrade = repo.carregar_todos().unwrap();
        assert!(!apos_upgrade.contains_key("base"));
        assert!(apos_upgrade.contains_key("base-ng"));
        // dep2 ficou como único dono de libbase.so -> despromovido para NOVOS!
        assert_eq!(apos_upgrade["dep2"].novos.len(), 2);
        assert!(apos_upgrade["dep2"].partilhados.is_empty());
        // libbase-ng.so está PARTILHADO entre base-ng e dep1
        assert_eq!(apos_upgrade["dep1"].partilhados.len(), 1);
        assert_eq!(
            apos_upgrade["dep1"].partilhados[0].referenced_by,
            BTreeSet::from(["base-ng".into(), "dep1".into()])
        );

        // Remoção em cascata de base-ng + dep1 -> único dono restante de tudo desaparece sem deixar lixo
        repo.processar_remocao_lote(&["base-ng".into(), "dep1".into()], true)
            .unwrap();
        let apos_rem = repo.carregar_todos().unwrap();
        assert_eq!(apos_rem.keys().cloned().collect::<Vec<_>>(), vec!["dep2"]);

        let _ = fs::remove_dir_all(&dir);
    }
}
