# CHECKLIST — PkGUI (`pkgui`) para FreeBSD

Estado atual do projeto, tarefas pendentes (**A FAZER**) e propostas de melhoria (**MAIS-VALIAS**).

---

## ✅ FEITO

- **Núcleo de Tema Neutro (`libs/egui_tema_base`)**
  - Paleta semântica limpa (inspirada em Adwaita) sem acoplamento a GTK4/XFCE.
  - Modos `Claro`, `Escuro` e `Sistema` persistidos em `${XDG_CONFIG_HOME:-~/.config}/pkgui/settings.conf`.
  - Correção de literais `f32` para compilação limpa sem avisos `float_literal_f32_fallback`.
- **Interface Gráfica `egui` (`src/ui.rs`)**
  - Barra superior com pesquisa, `--dry-run`, `Refresh`, `Update All`, `Upgrade All` e seletor compacto `Claro | Escuro | Sistema`.
  - Barra lateral esquerda organizada em 3 blocos (Vistas, Ações adaptativas + Automatização + `Manifesto`, `Preferences` + `Quit`).
  - Ícones vetoriais embutidos via `egui-phosphor` (`0.9`) nos botões da barra superior, barra lateral, modais e estados vazios, sem dependência de temas externos.
  - Lista central alinhada em 2 colunas (`Nome` e `Descrição` com *word-wrap*), ordenada do mais recentemente instalado para o mais antigo.
  - 1 clique seleciona o pacote (habilitando botões na barra lateral); duplo clique abre a janela de **Detalhes** (com metadados compactos, estado `Manual`/`Auto`, dependências clicáveis, estado do manifesto, rodapé de 2 filas nos instalados / 1 fila nos disponíveis e botão **`Manual (man)`** visível apenas em pacotes instalados para ler páginas `man` locais).
  - Janela modal **Preferências** com seletor `ComboBox` de idiomas lendo diretamente os catálogos `po/*.po` (16 idiomas incluídos) e fallback automático de fontes CJK do sistema FreeBSD.
  - Janela modal **`Manifesto`** móvel, redimensionável, ordenação mais recente primeiro, barra de filtros repartida por toda a largura (`Todos`, `NOVOS`, `PARTILHADOS`, `$HOME`) e fecho funcional (`Close` / `×` / `Esc`), com barras de título escuras consistentes em todas as modais.
  - Execução assíncrona de comandos `pkg` com caixa modal de progressão animada e cursor em ampulheta (`Wait`).
- **Motor de Manifestos e Segurança (`src/manifest.rs`, `src/fs_ops.rs`, `src/pkg.rs`)**
  - Classificação atómica `NOVOS` vs `PARTILHADOS` e promoção/reconciliação em colisões.
  - Proteção estrita de `$HOME` e de pacotes críticos (`pkg`, `AppStream`, `xorg`, `xfce4`).
  - Gestão do estado automático (`pkg set -y -A 0/1`) para retirar/marcar automatização e análise transitiva de remoção em cascata antes de `pkg delete`.
  - CLI completa (`gui`, `install`, `remove`, `set-auto`, `info`, `--dry-run`, `--elevate`, `--manifest-dir`, `--tema`).
- **Internacionalização (`po/`, `build.rs`, `src/i18n.rs`)**
  - Catálogos GNU gettext separados em `po/` (`LINGUAS`, `pkgui.pot`, `en_US.po`, `pt_PT.po`, `pt_BR.po`, `de.po`, `es.po`, `fr.po`, `it.po`, `nl.po`, `pl.po`, `cs.po`, `ru.po`, `uk.po`, `ja.po`, `zh_CN.po`, `zh_TW.po`, `ko.po`), todos validados com `msgfmt --check`.
  - O `build.rs` descobre automaticamente todos os `.po` em `po/`, gera as tabelas embutidas e compila `.mo` quando `msgfmt` está disponível (com suporte adicional em runtime via `PKGUI_PODIR` ou `./po`), permitindo adicionar novos idiomas apenas criando `po/<codigo>.po`.
- **Correção de Detalhes em Pacotes Disponíveis (`src/pkg.rs`)**
  - Separação entre `SCALAR_LOCAL` (`%a`) e `SCALAR_REMOTE` para `pkg rquery -U`, evitando `Unknown query format key: '%a'` ao abrir detalhes de pacotes não instalados (ex.: `0ad`).
- **Documentação & Manual FreeBSD (`README.md`, `MANUAL.md`, `man/pkgui.1`)**
  - Manual completo de utilização para FreeBSD (`MANUAL.md`) e página de manual oficial `mdoc(7)` em `man/pkgui.1` (`man pkgui`).

---

## 📋 A FAZER / VALIDAR NO FREEBSD

- [ ] **Validar pesquisa por binários e dependências diretas no FreeBSD (ex.: `"wpctl"` → `wireplumber`)**
  - *Correções aplicadas no código*:
    - `build_installed_search_index()` agora usa leitura tolerante a avisos em `stderr` (`run_query_lenient`), tenta `%n\t%Fp`, faz fallback automático para `%n\t%Fn` e depois para `pkg info -la`.
    - Pesquisa direta no disco em `/usr/local/{bin,sbin,libexec}` e `$PATH` com resolução de dono via `pkg which -q` (`search_installed_binaries`).
    - Correção de `parse_provides_output()` para ler linhas de continuação indentadas do `pkg provides` (sem repetir `Filename:`) e dar prioridade a `/bin/`, `/sbin/` e `/libexec/`.
    - A vista **`Available`** consulta também o índice de pacotes instalados e resultados de binários locais, e pesquisas sem resultados em `Installed` oferecem botão direto **"Procurar em Available"**.
  - *Por validar no FreeBSD*: compilar e testar `"wpctl"` tanto com `wireplumber` instalado como apenas disponível no repositório (com e sem `ports-mgmt/pkg-provides`).

- [ ] **Validar gestão de automatização (`pkg set -A 0/1`) e proteção contra remoção em cascata (`mpc` → `nvidia` / `xfce`)**
  - *Motivação*: ao remover um pacote aparentemente simples como `mpc`, o `pkg delete` pode apagar em cascata dependentes reversos críticos (`nvidia`, plugins do `xfce`, `xorg`), e pacotes com flag `automatic = 1` acabam removidos em `pkg autoremove` / vista `Orphans`.
  - *Correções aplicadas no código*:
    - Leitura de `%a` em pacotes instalados e nos Detalhes (`Manual` vs `Auto`).
    - Botão na barra lateral e nos Detalhes para **Retirar Automatização (`pkg set -y -A 0`)** ou **Marcar Automático (`pkg set -y -A 1`)**, além do subcomando `pkgui set-auto`.
    - Cálculo transitivo de dependentes reversos via `pkg query -a '%n\t%rn'` (sem precisar de root) antes da confirmação de remoção: a modal lista **todos** os pacotes afetados em cascata e exige confirmação explícita por checkbox se envolver pacotes críticos (`nvidia*`, `xfce*`, `xorg*`, `drm-*`, `mesa-*`, `wayland`, `pkg`, `AppStream`).
  - *Por validar no FreeBSD*: testar `--dry-run` e operação real em um pacote com dependentes reversos e com `set-auto`.

- [ ] **Validar troca instantânea dos 16 idiomas, fontes CJK e ícones `egui-phosphor` em FreeBSD**
  - *Por validar no FreeBSD*: confirmar que `cargo build` descarrega e compila `egui-phosphor = "0.9"` sem erros e testar os idiomas em `Preferências -> Language` (instalando `noto-jp`/`noto-sc`/`noto-tc`/`noto-kr` caso pretenda validar CJK).

- [ ] **Consolidar teclas de direção (`←`, `→`, `Ctrl+←`, `Ctrl+→`) no X11/XFCE**
  - Confirmar comportamento da caixa de pesquisa após remoção de `.event_filter` (compatibilidade `egui 0.31.0`) e validar com `PKGUI_DEBUG_KEYS=1 cargo run` caso algum atalho XKB/XFCE esteja a consumir as setas antes do `winit`.

---

## 💡 MAIS-VALIAS SUGERIDAS

- [ ] **Virtualização da tabela (`ScrollArea::show_rows`) na vista `Available`**
  - Remover o limite atual de 200 resultados apresentando dezenas de milhares de pacotes sem perda de fluidez nem consumo excessivo de CPU/memória.
- [ ] **Ordenação clicável nas colunas e filtros por categoria Ports**
  - Clicar em `Nome` ou `Descrição` para alternar ordenação ascendente/descendente, mais filtro rápido por categoria (`audio`, `devel`, `www`, `x11`, etc.).
- [ ] **Separador de ficheiros instalados e ações rápidas nos Detalhes**
  - Mostrar a lista completa e pesquisável de ficheiros do pacote nos Detalhes, com botão para copiar caminhos ou copiar o comando `pkg` equivalente.
- [ ] **Seleção múltipla (checkboxes) em `Updates` e `Orphans`**
  - Permitir escolher exatamente quais atualizações aplicar ou quais órfãos remover seletivamente, mantendo as ações em lote.
- [ ] **Suporte a `pkg lock` / `pkg unlock` (bloqueio de versão)**
  - Botão nos Detalhes para bloquear/desbloquear pacotes críticos ou com versão fixa, exibindo um badge de cadeado na lista principal.
- [ ] **Exportação de relatório de manifestos e histórico da sessão**
  - Exportar o resumo `NOVOS` / `PARTILHADOS` / `$HOME` em Markdown ou JSON e consultar um histórico simples das operações executadas.
- [ ] **Integração nativa de desktop FreeBSD (Port / `.desktop` / Polkit)**
  - Incluir ficheiro `.desktop`, ícone da aplicação, política `.policy` para o `pkexec` e receita base de *FreeBSD Port* (`Makefile` + `pkg-plist`) com catálogos `.mo` opcionais.
