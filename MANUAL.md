# Manual de Utilização — PkGUI (`pkgui`) para FreeBSD

Este manual descreve em detalhe a instalação, configuração e utilização diária do **PkGUI (`pkgui`)** em **FreeBSD 13, 14 e 15+**, tanto na interface gráfica (**`egui`**) como na linha de comandos (**`CLI`**), incluindo rastreabilidade atómica de manifestos (**`NOVOS`** vs **`PARTILHADOS`**), leitura de manuais offline (`man`), e suporte multilingue com **16 idiomas** (latinos, cirílicos e CJK) carregados dinamicamente de `po/*.po`.

---

## 1. Visão Geral e Princípios de Segurança

O `pkgui` atua como camada gráfica e de auditoria sobre o gestor oficial **`pkg`** do FreeBSD:

1. **Classificação atómica de ficheiros (`NOVOS` vs `PARTILHADOS`)**:
   - **`NOVOS`**: ficheiros ou diretórios introduzidos exclusivamente por um único pacote (`referenced_by.len() == 1`).
   - **`PARTILHADOS`**: ficheiros/bibliotecas referenciados por dois ou mais pacotes. Quando um novo pacote colide num caminho existente, o recurso é promovido a `PARTILHADOS` em ambos os manifestos; na remoção de um pacote, os caminhos `PARTILHADOS` permanecem intactos até que o último pacote proprietário seja removido.
2. **Proteção absoluta de `$HOME`**:
   - Todos os caminhos de sistema são validados como absolutos e externos a `$HOME`.
   - Ficheiros ou pastas de configuração pessoal (`~/.config/...`, `~/.<pacote>`) **nunca são apagados automaticamente** durante uma desinstalação.
3. **Proteção de pacotes críticos e remoção em cascata**:
   - Pacotes essenciais (`pkg`, `AppStream`, `xorg`, `xfce4`) estão bloqueados contra remoção acidental.
   - Antes de remover qualquer pacote, o `pkgui` calcula transitivamente os dependentes reversos (`pkg query -a '%n\t%rn'`) e exige confirmação explícita se a cascata afetar ambiente gráfico ou controladores (`nvidia*`, `xfce*`, `xorg*`, `drm-*`, `mesa-*`, `wayland`, etc.).
4. **Modo de simulação (`--dry-run`)**:
   - Permite pré-visualizar comandos `pkg -n` e planos de manifesto sem alterar o sistema nem gravar alterações em disco.

---

## 2. Instalação e Preparação no FreeBSD

### 2.1. Dependências necessárias
Num terminal FreeBSD (como `root` ou com `doas`/`sudo`):

```sh
pkg install rust pkgconf gettext-tools polkit mesa-libs libxkbcommon
```

> **Nota para pesquisa avançada em pacotes ainda não instalados**: opcionalmente, instale e atualize `ports-mgmt/pkg-provides` para pesquisar executáveis/ficheiros dentro de pacotes do catálogo remoto (`pkg install pkg-provides && pkg provides -u`).
>
> **Nota para idiomas CJK (Japonês, Chinês e Coreano)**: a interface carrega automaticamente fontes de sistema FreeBSD em `/usr/local/share/fonts/` quando instaladas (`noto-jp`, `noto-sc`, `noto-tc`, `noto-kr`, `wqy`, `ipa-pgothic` ou `unfonts-core`).

### 2.2. Compilar e testar
Na pasta raiz do projeto `pkgui/`:

```sh
# Executar testes unitários (parsers, manifestos, i18n/Polaco, manuais locais e $HOME)
cargo test

# Compilar em modo release (otimizado)
cargo build --release
```

### 2.3. Instalar o binário, página `man` e catálogos de idiomas
```sh
# 1. Instalar o executável
doas install -m 0755 target/release/pkgui /usr/local/bin/pkgui

# 2. Instalar a página de manual FreeBSD (acessível via `man pkgui` e dentro da própria GUI)
doas mkdir -p /usr/local/share/man/man1
doas install -m 0644 man/pkgui.1 /usr/local/share/man/man1/pkgui.1

# 3. Opcional: instalar catálogos .po para descoberta dinâmica fora da pasta do projeto
doas mkdir -p /usr/local/share/pkgui/po
doas install -m 0644 po/*.po /usr/local/share/pkgui/po/
```

### 2.4. Configurar elevação de privilégios (`pkexec`, `doas` ou `sudo`)
- **Na interface gráfica (Desktop XFCE / KDE / MATE / Wayland)**: certifique-se de que um agente Polkit está ativo na sessão (ex.: `mate-polkit`, `lxqt-policykit-agent` ou `polkit-gnome`) para que o `pkexec` apresente a caixa de palavra-passe ao instalar, remover ou atualizar pacotes.
- **Com `doas`** (`/usr/local/etc/doas.conf`):
  ```conf
  permit persist :wheel
  ```
  E arranque o `pkgui` com `pkgui --elevate doas` quando trabalhar a partir do terminal.

---

## 3. Guia da Interface Gráfica (`GUI`)

Arranque a aplicação com `pkgui` (ou `pkgui gui`).

### 3.1. Barra Superior
Da esquerda para a direita:
1. **Pesquisa instantânea**: filtra por nome, descrição, origem Ports, executáveis/ficheiros instalados (ex.: procurar `wpctl` encontra `wireplumber`), dependências diretas (`%dn`), bibliotecas fornecidas (`%b`) e `pkg-provides` (na vista *Disponíveis*).
   - Suporta edição completa com `←`, `→`, `Ctrl+←`/`→`, `Home`, `End`, `Shift+setas`, `Ctrl+A` e botão `×` para limpar.
2. **`Dry-run`**: liga/desliga o modo de simulação seguro sem escrita em disco.
3. **`Refresh`**: recarrega manifestos locais, limpa cache remota e atualiza a lista atual.
4. **`Update All`**: sincroniza os repositórios (`pkg update`) em segundo plano.
5. **`Upgrade All`**: atualiza os pacotes instalados (`pkg upgrade -y`) em segundo plano.
6. **Seletor de Tema (`Light | Dark | System`)**: altera o tema imediatamente e guarda-o em `settings.conf`.

### 3.2. Barra Lateral Esquerda
Dividida em 3 blocos:
- **Vistas**:
  - **Installed**: pacotes instalados, ordenados do mais recente para o mais antigo.
  - **Available**: catálogo completo do repositório FreeBSD (mostra os primeiros 200 sem filtro; pesquisa em todo o catálogo ao escrever).
  - **Updates**: pacotes com nova versão disponível (`pkg upgrade -n -U`).
  - **Orphans**: dependências automáticas sem dependentes reversos, com botão de limpeza em lote **Remove All Orphans**.
- **Ações Contextuais e Auditoria**:
  - **Install / Remove / Reinstall**: ativados consoante o pacote selecionado na tabela.
  - **Mark Manual / Mark Auto**: altera a flag `automatic` (`pkg set -y -A 0/1`) para impedir que um pacote útil seja removido por `pkg autoremove`.
  - **Manifest**: abre a janela de auditoria de manifestos.
- **Sistema**:
  - **Preferences**: aparência e idioma.
  - **Quit**: fecha a aplicação.

### 3.3. Lista Central e Janela de Detalhes
- **1 clique**: seleciona o pacote para usar os botões laterais.
- **Duplo clique**: abre a janela modal **Detalhes** (com metadados completos, dependências clicáveis, dependentes reversos e secção de Manifesto).
- **Botões inferiores nos Detalhes**:
  - **Pacotes instalados** apresentam duas filas organizadas:
    - *Fila superior*: **`Mark Manual` / `Mark Auto`** e **`Manual (man)`**.
    - *Fila inferior*: **`Cancel`** à esquerda; **`Reinstall`** e **`Remove`** (ou **`Protected Package`**) à direita.
  - **Pacotes disponíveis (não instalados)** mantêm uma única fila simples com **`Cancel`** e **`Install`** (o botão `Manual (man)` fica oculto).

### 3.4. Leitor Offline de Manuais (`Manual (man)`)
Disponível **exclusivamente nos Detalhes de pacotes instalados**:
- Lista automaticamente todas as páginas `man` incluídas nos ficheiros do pacote (ex.: `wireplumber(1)`, `wpctl(1)`, `wireplumber.conf(5)`).
- Permite ainda consultar qualquer comando/manual já instalado no sistema FreeBSD através do campo `man` (ex.: `uname`, `nc`, `pkg`, `8 pkg`, `pkgui`) e filtrar linhas dentro do documento sem depender de rede.

### 3.5. Janela `Manifesto`
- Móvel e redimensionável; fecha com **`Close`**, **`×`** ou tecla **`Esc`**.
- Barra de filtros distribuída a toda a largura: campo de pesquisa por pacote/caminho à esquerda e botões **`All | NOVOS | PARTILHADOS | $HOME`** espaçados até à direita.
- Permite registar instantaneamente pacotes instalados antes de utilizar o `pkgui` através de **`Register <nome>`**.

### 3.6. Preferências e Idiomas (`po/*.po`, 16 idiomas incluídos)
- Em **Preferences → Language**, a **ComboBox** lê diretamente os catálogos GNU gettext em `po/*.po`:
  - `System` (segue `LANGUAGE` / `LC_ALL` / `LC_MESSAGES` / `LANG` do FreeBSD)
  - `English (US)` (`en_US`)
  - `Português (Portugal)` (`pt_PT`)
  - `Português (Brasil)` (`pt_BR`)
  - `Deutsch` (`de`)
  - `Español` (`es`)
  - `Français` (`fr`)
  - `Italiano` (`it`)
  - `Nederlands` (`nl`)
  - `Polski` (`pl`)
  - `Čeština` (`cs`)
  - `Русский` (`ru`)
  - `Українська` (`uk`)
  - `日本語` (`ja`)
  - `简体中文` (`zh_CN`)
  - `繁體中文` (`zh_TW`)
  - `한국어` (`ko`)
- A troca de idioma é **imediata** sem reiniciar a aplicação e fica guardada em `~/.config/pkgui/settings.conf`.
- Para adicionar outro idioma sem alterar código Rust: copie `po/pkgui.pot` para `po/<codigo>.po`, defina `"Language: <codigo>\n"` e `"X-Language-Name: <Nome>\n"`, traduza os `msgstr` e coloque o ficheiro em `po/` (ou em `PKGUI_PODIR`).

### 3.7. Atalhos e Comportamento das Janelas
- **`Esc`**: fecha automaticamente a janela modal ativa mais acima (Confirmar Remoção → Manual → Detalhes → Manifesto → Preferências).
- **`Enter`** no campo `man` dentro do leitor de Manual: abre de imediato o manual do comando escrito.

---

## 4. Guia da Linha de Comandos (`CLI`)

```sh
pkgui [OPÇÕES] [COMANDO]
```

| Subcomando / Opção | Descrição |
| --- | --- |
| `pkgui` / `pkgui gui` | Inicia a interface gráfica `egui` |
| `--dry-run` | Simula operações sem modificar pacotes nem manifestos |
| `--elevate <auto\|root\|pkexec\|doas\|sudo>` | Define o método de elevação de privilégios |
| `--manifest-dir <DIR>` | Usa um diretório personalizado para os manifestos JSON |
| `--tema <claro\|escuro\|sistema>` | Define o tema inicial da GUI |
| `install <PACOTE> [--home-config <PADRAO>]` | Instala e cria/atualiza o manifesto (`NOVOS`/`PARTILHADOS`/`$HOME`) |
| `remove <PACOTE>` | Analisa cascata, remove apenas `NOVOS`, preserva `PARTILHADOS` e `$HOME` |
| `set-auto <PACOTE> [--auto]` | Marca como Manual (`-A 0`, omissão) ou Automático (`--auto` → `-A 1`) |
| `info <PACOTE>` | Mostra no terminal o manifesto registado do pacote |

### Exemplos práticos
```sh
# Arrancar em Polaco com tema escuro e simulação ativa
LANGUAGE=pl pkgui --tema escuro --dry-run

# Simular instalação com doas e registar pasta em $HOME para auditoria
pkgui --dry-run --elevate doas install neovim --home-config .config/nvim

# Proteger uma dependência contra `pkg autoremove`
pkgui set-auto wireplumber

# Consultar manifesto registado
pkgui info wireplumber

# Abrir este manual no terminal após instalar man/pkgui.1
man pkgui
```

---

## 5. Ficheiros, Variáveis de Ambiente e Resolução de Problemas

| Ficheiro / Variável | Finalidade |
| --- | --- |
| `~/.local/share/pkgui/manifests/*.json` | Manifestos do utilizador normal |
| `/var/db/pkgtrace/manifests/*.json` | Manifestos ao executar como `root` |
| `~/.config/pkgui/settings.conf` | Tema e idioma guardados pela GUI |
| `PKGUI_PKG_BIN` / `PKGUI_PKEXEC_BIN` | Caminhos alternativos para `pkg` e `pkexec` |
| `PKGUI_PODIR` / `PKGUI_LOCALEDIR` | Diretórios personalizados para ficheiros `.po` e `.mo` |
| `PKGUI_DEBUG_KEYS=1` | Diagnóstico de teclas em sessões X11/XFCE/Wayland |

### Problemas comuns
- **Erro `authentication was cancelled`**: inicie um agente Polkit na sessão (`mate-polkit`, `lxqt-policykit-agent`, etc.) ou execute num terminal com `--elevate doas` / `--elevate sudo`.
- **Vista `Available` vazia**: clique em **`Update All`** na barra superior (ou execute `doas pkg update`).
- **Erro de compilação com `gettext-sys`**: confirme `pkg install gettext-tools pkgconf`.
- **Setas (`←`, `→`, `Home`, `End`) não respondem no XFCE/X11**: teste com `PKGUI_DEBUG_KEYS=1 cargo run` e confirme que nenhum atalho do gestor de janelas está a intercetar essas teclas; em alternativa `Ctrl+B`/`Ctrl+F` e `Alt+B`/`Alt+F` também navegam na pesquisa.
