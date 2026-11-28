# PkGUI (`pkgui`) — Gestor de Pacotes e Auditor de Manifestos para FreeBSD

Interface gráfica em **`egui`** (sem GTK) e utilitário CLI em **Rust** para o gestor de pacotes **`pkg`** do FreeBSD, com rastreabilidade atómica de ficheiros **NOVOS** vs **PARTILHADOS**, proteção absoluta de `$HOME` e uma biblioteca de estilo universal em `libs/egui_tema_base`.

---

## 1. Objetivos e Requisitos Gerais

### Filosofia e Regras de Segurança
- **Rastreabilidade (`NOVOS` vs `PARTILHADOS`)**:
  - **`NOVOS`**: ficheiros, diretórios ou acréscimos pontuais em ficheiros introduzidos apenas pelo pacote alvo (`referenced_by.len() == 1`).
  - **`PARTILHADOS`**: recursos referenciados por mais do que um pacote (`referenced_by.len() > 1`), incluindo bibliotecas e dados em `/usr/local/lib`, `/usr/local/share` e `/usr/local/etc`. Na instalação de um segundo pacote que colide num caminho, o recurso é automaticamente promovido para `PARTILHADOS` em ambos os manifestos; na remoção, é preservado enquanto existir outro pacote a referenciá-lo, regressando a `NOVOS` quando restar apenas 1 dono.
- **Proteção estrita de `$HOME`**:
  - A aplicação valida que todos os caminhos de sistema manipulados são absolutos, normalizados e externos a `$HOME`.
  - Ficheiros ou pastas de configuração do utilizador (`~/.config/<pacote>`, `~/.<pacote>`) **nunca são apagados automaticamente**; são apenas detetados e apresentados para decisão manual.
- **Proteção de pacotes críticos do sistema**:
  - Os pacotes essenciais (`pkg`, `AppStream`, `xorg`, `xfce4`) estão protegidos contra remoção acidental (na GUI e na CLI).
- **Persistência atómica**:
  - Os manifestos em JSON são gravados em ficheiro temporário no mesmo diretório com `sync_all()` seguido de `rename()`, evitando corrupção em caso de falha.
- **Sem acoplamento a GTK4**:
  - Toda a estética limpa (inspirada em Adwaita: paleta semântica, cantos arredondados, barras de deslocamento e modos Claro/Escuro/Sistema) reside no crate reutilizável `libs/egui_tema_base`.

---

## 2. Requisitos do Sistema (FreeBSD)

### Requisitos Obrigatórios
- **Sistema Operativo**: FreeBSD 13, 14 ou 15+.
- **Gestor de Pacotes**: `pkg` funcional (`/usr/sbin/pkg` ou `/usr/local/sbin/pkg`).
- **Toolchain Rust**: `rust` e `cargo` (Rust 1.78 ou superior recomendado, edição 2021).
- **Internacionalização (`gettext-rs`)**: biblioteca `gettext` de sistema (`gettext-runtime` / `gettext-tools`).
- **Elevação de privilégios** (para operações de escrita no sistema):
  - `polkit` + agente gráfico (`pkexec`) — recomendado para uso na interface gráfica;
  - ou `doas` / `sudo`, ou execução direta como `root`.
- **Ambiente gráfico** (para o modo GUI `egui`/`eframe`):
  - Sessão X11 ou Wayland com suporte OpenGL/Mesa e bibliotecas base (`libX11`, `libxkbcommon`, `mesa-libs`, fontes de sistema).

### Instalação de Dependências no FreeBSD
```sh
pkg install rust pkgconf gettext-tools polkit mesa-libs libxkbcommon
```
*(Se já tiver ambiente de trabalho como XFCE, KDE, GNOME ou Wayland funcional, `mesa-libs`, `polkit` e as bibliotecas X11/Wayland normalmente já se encontram instaladas. Para exibir idiomas asiáticos CJK como Japonês, Chinês ou Coreano na GUI, instale também as fontes correspondentes, por ex. `noto-jp`, `noto-sc`, `noto-tc` ou `noto-kr`.)*

---

## 3. Compilação, Testes e Instalação

A partir da raiz do projeto (`pkgui/`):

```sh
# Compilar em modo debug e executar a interface gráfica
cargo run

# Compilar binário otimizado (release)
cargo build --release

# Executar o binário compilado
./target/release/pkgui

# Executar testes unitários (parsers, manifestos, proteção de $HOME e i18n)
cargo test
```

### Instalação opcional no sistema
```sh
doas install -m 0755 target/release/pkgui /usr/local/bin/pkgui
doas mkdir -p /usr/local/share/man/man1
doas install -m 0644 man/pkgui.1 /usr/local/share/man/man1/pkgui.1
```

> Consulte também o guia completo do utilizador em **`MANUAL.md`** ou, após instalar a página de manual, execute `man pkgui`.

---

## 4. Manual de Utilização — Interface Gráfica (`GUI`)

Iniciar a aplicação sem subcomandos (ou com `pkgui gui`) abre a janela principal **PkGUI - FreeBSD Software Manager**:

### 4.1. Barra Superior (`TopBar`)
Da esquerda para a direita:
1. **Caixa de Pesquisa (`Search packages...`)**: filtra instantaneamente na vista atual por:
   - **nome, descrição ou origem Ports** do pacote;
   - **executáveis e ficheiros instalados** (ex.: pesquisar `wpctl` encontra `wireplumber`, destacando `[bin: /usr/local/bin/wpctl]`);
   - **dependências diretas** (`%dn`) e **bibliotecas partilhadas fornecidas** (`%b`);
   - em **Available**, se o plugin opcional `pkg-provides` estiver instalado e atualizado (`pkg provides -u`), também consulta ficheiros de pacotes ainda não instalados.
   - Suporta edição completa com teclas de navegação (`←`, `→`, `Ctrl+←`/`→`, `Home`, `End`, `Shift+setas`, `Ctrl+A`, bem como `Ctrl+B`/`Ctrl+F` e `Alt+B`/`Alt+F`) e botão `×` para limpar.
2. **`--dry-run`**: quando marcado, ativa o modo de simulação — executa `pkg install -n` / `pkg delete -n` sem alterar pacotes nem modificar ficheiros ou manifestos em disco.
3. **`Refresh`**: recarrega os manifestos em disco, limpa a cache de disponíveis e atualiza a vista ativa.
4. **`Update All`**: sincroniza os repositórios FreeBSD (`pkg update`) em segundo plano.
5. **`Upgrade All`**: atualiza todos os pacotes instalados com atualização disponível (`pkg upgrade -y`) em segundo plano.
6. **Seletor de Tema (`Claro | Escuro | Sistema`)**: alterna imediatamente o esquema de cores e guarda a escolha para os próximos arranques.

### 4.2. Barra Lateral Esquerda (em 3 blocos)
1. **Bloco de Vistas**:
   - **`Installed`**: lista os pacotes instalados no sistema, **ordenados do mais recentemente instalado para o mais antigo** (com base no timestamp do `pkg` e do manifesto).
   - **`Available`**: consulta o catálogo remoto (`pkg rquery -U`). Sem termo de pesquisa apresenta os primeiros 200 resultados; ao escrever na caixa de pesquisa, filtra em todo o catálogo em memória.
   - **`Updates`**: lista os pacotes instalados que possuem versão mais recente nos repositórios (`pkg upgrade -n -U`).
   - **`Orphans`**: lista pacotes instalados automaticamente sem dependentes reversos (excluindo pacotes críticos). Mostra o botão **`Remove All Orphans`** no cabeçalho central quando existirem órfãos.
2. **Bloco de Ações e Auditoria**:
   - **`Install`**: ativo quando um pacote **não instalado** está selecionado na lista.
   - **`Remove`**: ativo quando um pacote **instalado e não crítico** está selecionado (abre confirmação com resumo `NOVOS`/`PARTILHADOS`/`$HOME` e análise transitiva de **remoção em cascata** antes de executar `pkg delete`).
   - **`Reinstall`**: ativo quando um pacote **instalado** está selecionado (`pkg install -f -y`).
   - **`Retirar Automatização` / `Marcar Automático`**: alterna a flag `automatic` (`pkg set -y -A 0/1`) para proteger dependências úteis contra `pkg autoremove` ou remoção na vista `Orphans`.
   - **`Manifesto`**: abre a janela modal de auditoria com todos os manifestos registados.
3. **Bloco de Sistema**:
   - **`Preferences`**: permite configurar **Aparência** (`Claro`, `Escuro`, `Sistema`) e **Idioma** (`System`, `English (US)`, `Português (Portugal)`, `Português (Brasil)`, `Deutsch`, `Español`, `Français`, `Italiano`, `Nederlands`, `Polski`, `Čeština`, `Русский`, `Українська`, `日本語`, `简体中文`, `繁體中文`, `한국어`) com troca instantânea na interface.
   - **`Quit`**: fecha a aplicação.

### 4.3. Lista Central e Janela de Detalhes
- A tabela central apresenta **2 colunas alinhadas à esquerda**: **`Nome`** e **`Descrição`** (com quebra de linha automática / *word-wrap*).
- **Badges na coluna `Nome`**:
  - `M`: o pacote já possui manifesto `NOVOS/PARTILHADOS` registado.
  - `✔`: pacote já instalado (mostrado na vista `Available`).
  - `↑`: atualização disponível (vista `Updates`).
  - `Órfão`: pacote órfão elegível para limpeza (vista `Orphans`).
- **Interação com a lista**:
  - **1 clique**: seleciona o pacote (habilitando os botões `Install`, `Remove` e `Reinstall` na barra lateral).
  - **Duplo clique**: abre a **Janela de Detalhes do Pacote**.

#### Dentro da Janela de Detalhes
- **Cabeçalho e metadados**: nome, versão, estado (`✔ Instalado` / `Não instalado`), modo (`Auto` / `Manual`) e tabela compacta (`Origem`, `Categorias`, `Manutenção`, `Licença`, `Arquitetura`, `Tamanho` e `Website`).
- **Secções expansíveis**:
  - **Dependências** e **Dependentes reversos** (clicar numa dependência abre os respetivos detalhes).
  - **Descrição** completa do pacote.
  - **Manifesto do Pacote**: lista `NOVOS` (`+`), `PARTILHADOS` (`*`) e caminhos `$HOME` protegidos (`~`); permite registar manifestos em pacotes já instalados via **`Registar Manifesto Agora`**.
- **Leitor offline `Manual (man)` (apenas em pacotes instalados)**:
  - Visível exclusivamente nos detalhes de pacotes instalados (oculto nos disponíveis), abre o leitor de páginas `man` locais do pacote bem como de qualquer comando já instalado no sistema (ex.: `uname`, `nc`, `pkg`, `pkgui`) com filtragem de texto.
- **Barra inferior adaptativa**:
  - **Pacotes instalados**: duas filas organizadas — *fila superior* com **`Mark Manual` / `Mark Auto`** e **`Manual (man)`**; *fila inferior* com **`Cancel`**, **`Reinstall`** e **`Remove`** (ou **`Protected Package`**).
  - **Pacotes disponíveis**: fila única com **`Cancel`** e **`Install`**.
- Todas as janelas modais possuem barra de título escura de alto contraste e fecham com **`Esc`**.

### 4.4. Janela `Manifesto`
- Janela **móvel e redimensionável** aberta pelo botão **`Manifesto`** da barra lateral.
- Apresenta os manifestos ordenados do **mais recente para o mais antigo**.
- Inclui:
  - indicação do diretório de armazenamento ativo;
  - botão rápido **`Registar <pacote>`** caso tenha um pacote instalado selecionado sem manifesto;
  - campo de pesquisa à esquerda e filtros repartidos por toda a largura (**`All`**, **`NOVOS`**, **`PARTILHADOS`**, **`$HOME`**);
  - botão **`Close`** (`×` ou **`Esc`**) para fechar.

### 4.5. Progresso em Segundo Plano
- Todas as operações de escrita ou consulta remota (`Install`, `Remove`, `Reinstall`, `Update All`, `Upgrade All`, `Remove All Orphans` e carregamento inicial de `Available`) correm em *thread* separada:
  - exibem uma caixa modal de progressão com barra animada, *spinner* e tempo decorrido;
  - alteram o cursor para ampulheta (`Wait`) enquanto aguardam o `pkg` e o agente de autenticação.

---

## 5. Manual de Utilização — Linha de Comandos (`CLI`)

```text
pkgui [OPÇÕES] [COMANDO]
```

### Opções Globais
| Opção | Valores / Descrição |
| --- | --- |
| `--dry-run` | Simula a operação (`pkg -n` e simulação de manifestos) sem alterar o sistema |
| `--elevate <MODO>` | `auto` *(omissão)*, `root`, `pkexec`, `doas`, `sudo` |
| `--manifest-dir <DIR>` | Define manualmente o diretório onde os manifestos `.json` são lidos/gravados |
| `--tema <TEMA>` | `claro`, `escuro`, `sistema` |
| `-h`, `--help` | Mostra a ajuda completa gerada pelo `clap` |

### Subcomandos
- **`pkgui`** ou **`pkgui gui`** — Arranca a interface gráfica `egui`.
- **`pkgui install <PACOTE> [--home-config <PADRAO> ...]`** — Instala o pacote via `pkg`, lista os ficheiros instalados (`pkg info -l`) e cria/atualiza o manifesto (`NOVOS` vs `PARTILHADOS`), registando opcionalmente padrões relativos em `$HOME`.
- **`pkgui remove <PACOTE>`** — Calcula o plano de remoção (incluindo aviso transitivo de dependentes em cascata), reconcilia os manifestos (`NOVOS`, `PARTILHADOS`, `$HOME`) e executa `pkg delete`.
- **`pkgui set-auto <PACOTE> [--auto]`** — Marca um pacote instalado como Manual (`pkg set -y -A 0`, por omissão) para protegê-lo de `pkg autoremove`, ou como Automático (`--auto` → `pkg set -y -A 1`).
- **`pkgui info <PACOTE>`** — Imprime no terminal o manifesto registado do pacote (`NOVOS`, `PARTILHADOS` com `referenced_by` e caminhos `$HOME`).

### Exemplos Práticos (CLI)
```sh
# Arrancar interface gráfica em tema escuro com simulação ativa
pkgui --tema escuro --dry-run

# Simular instalação via CLI usando doas
pkgui --dry-run --elevate doas install dosbox

# Instalar um pacote e associar manualmente um caminho em $HOME para auditoria
pkgui install neovim --home-config .config/nvim

# Consultar o manifesto registado de um pacote
pkgui info dosbox

# Remover um pacote preservando ficheiros PARTILHADOS e $HOME
pkgui remove dosbox
```

---

## 6. Armazenamento, Preferências e Variáveis de Ambiente

| Recurso | Localização por Omissão |
| --- | --- |
| **Manifestos (utilizador normal)** | `${XDG_DATA_HOME:-~/.local/share}/pkgui/manifests/<pacote>.json` |
| **Manifestos (executado como `root`)** | `/var/db/pkgtrace/manifests/<pacote>.json` |
| **Preferências da GUI (tema e idioma)** | `${XDG_CONFIG_HOME:-~/.config}/pkgui/settings.conf` |

### Variáveis de Ambiente Suportadas
- `PKGUI_PKG_BIN`: caminho explícito para o binário `pkg`.
- `PKGUI_PKEXEC_BIN`: caminho explícito para o binário `pkexec`.
- `PKGUI_LOCALEDIR`: diretório personalizado para catálogos `.mo` (`pkgui.mo`).
- `PKGUI_PODIR`: diretório opcional com ficheiros `.po` carregados em *runtime* (por omissão lê também `./po`).
- `PKGUI_DEBUG_KEYS=1`: imprime no terminal (`stderr`) os eventos de teclado recebidos pelo `egui` para diagnóstico X11/Wayland.
- `XDG_DATA_HOME` / `XDG_CONFIG_HOME`: diretórios XDG para manifestos e preferências.

---

## 7. Estrutura do Projeto

```text
pkgui/
├── Cargo.toml                         # Workspace Cargo unificado
├── build.rs                           # Compila po/*.po em tabelas internas + .mo (via msgfmt)
├── README.md                          # Resumo técnico e arquitetura
├── MANUAL.md                          # Manual completo de utilização do PkGUI no FreeBSD
├── man/
│   └── pkgui.1                        # Página oficial man(1) em formato FreeBSD mdoc(7)
├── po/
│   ├── LINGUAS                        # Lista ordenada dos idiomas ativos
│   ├── pkgui.pot                      # Modelo POT GNU gettext para novos idiomas
│   ├── en_US.po                       # Inglês (EUA)
│   ├── pt_PT.po                       # Português (Portugal)
│   ├── pt_BR.po                       # Português (Brasil)
│   ├── de.po                          # Alemão
│   ├── es.po                          # Espanhol
│   ├── fr.po                          # Francês
│   ├── it.po                          # Italiano
│   ├── nl.po                          # Neerlandês
│   ├── pl.po                          # Polaco
│   ├── cs.po                          # Checo
│   ├── ru.po                          # Russo
│   ├── uk.po                          # Ucraniano
│   ├── ja.po                          # Japonês
│   ├── zh_CN.po                       # Chinês Simplificado
│   ├── zh_TW.po                       # Chinês Tradicional
│   └── ko.po                          # Coreano
├── libs/
│   └── egui_tema_base/
│       ├── Cargo.toml                 # Biblioteca universal de tema (feature "egui" opcional)
│       └── src/
│           ├── lib.rs                 # Núcleo neutro: Rgb, CorExt, Tema, PreferenciasApp, paleta
│           └── egui_style.rs          # Adaptador egui::Visuals, cantos, scrollbars e helpers UI
└── src/
    ├── main.rs                        # Entrypoint (i18n + encaminhamento GUI/CLI)
    ├── lib.rs                         # Reexportação da biblioteca base e módulos internos
    ├── cli.rs                         # Definição de argumentos e subcomandos clap
    ├── pkg.rs                         # Integração real com pkg + elevação + validação
    ├── manifest.rs                    # Motor atómico NOVOS/PARTILHADOS e reconciliação
    ├── fs_ops.rs                      # Proteção de $HOME e reversão de acréscimos marcados
    ├── i18n.rs                        # Motor gettext + leitor dinâmico dos ficheiros em po/
    └── ui.rs                          # Interface egui completa + tarefas em segundo plano
```

### Reutilização de `libs/egui_tema_base` noutras aplicações
A biblioteca base não depende do `pkg` nem de GTK4:
```rust
use egui_tema_base::{egui_style::aplicar_estilo_universal, ModoTema, PreferenciasApp};

let mut prefs = PreferenciasApp::new("MinhaApp");
prefs.modo_tema = ModoTema::Sistema;
aplicar_estilo_universal(ctx, &prefs);
```

---

## 8. Resolução de Problemas Comuns

- **`authentication was cancelled` ou erro de autorização na GUI**:
  - Certifique-se de que existe um agente Polkit em execução na sua sessão gráfica (ex.: `lxqt-policykit-agent`, `mate-polkit`, `polkit-gnome`, etc.), ou inicie pela linha de comandos especificando `--elevate doas` / `--elevate sudo` (num terminal) ou como `root`.
- **A vista `Available` surge vazia**:
  - Execute **`Update All`** na barra superior (ou `pkg update` como `root`) para descarregar o catálogo local do repositório FreeBSD.
- **Pacotes já instalados antes do `pkgui` não aparecem na janela `Manifesto`**:
  - É o comportamento esperado: o manifesto só passa a existir após instalar pelo `pkgui` ou ao clicar em **`Registar Manifesto Agora`** (nos Detalhes do pacote) / **`Registar <pacote>`** (na janela `Manifesto`).
- **Erro de compilação ligado a `gettext` (`gettext-sys`)**:
  - Confirme que o pacote `gettext-tools` está instalado (`pkg install gettext-tools pkgconf`).
- **Teclas de direção não respondem numa sessão X11/XFCE**:
  - Execute `PKGUI_DEBUG_KEYS=1 cargo run` num terminal e prima `←`, `→`, `Home`, `End` na caixa de pesquisa para verificar se os eventos chegam ao `winit`/`egui` (se não aparecer evento para `ArrowLeft`/`ArrowRight`, confirme as regras XKB com `setxkbmap -query` ou atalhos do XFCE; em alternativa, `Ctrl+B`/`Ctrl+F` e `Alt+B`/`Alt+F` também movem o cursor).
