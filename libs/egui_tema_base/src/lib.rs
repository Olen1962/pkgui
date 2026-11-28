#![allow(dead_code)]

//! Biblioteca base universal de identidade visual para aplicações em `egui` (sem GTK4).
//!
//! Preserva integralmente o núcleo de cores (`Rgb`, `CorExt`, `ModoTema`, `Tema`, `paleta`)
//! mantendo neutralidade entre ambientes de trabalho e permitindo configuração por aplicação
//! através de [`PreferenciasApp`].

#[cfg(feature = "egui")]
pub mod egui_style;

/// Tipo de cor RGB `(R, G, B)` com valores de 0 a 255.
pub type Rgb = (u8, u8, u8);

/// Extensão utilitária para converter tuplos `(u8, u8, u8)` diretamente
/// para formatos compatíveis com `egui`, shaders e motores gráficos, sem dependências externas.
pub trait CorExt {
    fn para_rgb_u8(self) -> (u8, u8, u8);
    fn para_rgba_u8(self, alfa: u8) -> (u8, u8, u8, u8);
    fn para_f64(self) -> (f64, f64, f64);
    fn para_rgba_f64(self, alfa: f64) -> (f64, f64, f64, f64);
    fn para_f32(self) -> (f32, f32, f32);
    fn para_rgba_f32(self, alfa: f32) -> (f32, f32, f32, f32);
    fn para_hex_u32(self) -> u32;
    fn misturar(self, outra: Rgb, fator: f32) -> Rgb;

    #[cfg(feature = "egui")]
    fn para_color32(self) -> egui::Color32;

    #[cfg(feature = "egui")]
    fn para_color32_alfa(self, alfa: u8) -> egui::Color32;
}

impl CorExt for Rgb {
    #[inline]
    fn para_rgb_u8(self) -> (u8, u8, u8) {
        (self.0, self.1, self.2)
    }

    #[inline]
    fn para_rgba_u8(self, alfa: u8) -> (u8, u8, u8, u8) {
        (self.0, self.1, self.2, alfa)
    }

    #[inline]
    fn para_f64(self) -> (f64, f64, f64) {
        (
            self.0 as f64 / 255.0,
            self.1 as f64 / 255.0,
            self.2 as f64 / 255.0,
        )
    }

    #[inline]
    fn para_rgba_f64(self, alfa: f64) -> (f64, f64, f64, f64) {
        (
            self.0 as f64 / 255.0,
            self.1 as f64 / 255.0,
            self.2 as f64 / 255.0,
            alfa.clamp(0.0, 1.0),
        )
    }

    #[inline]
    fn para_f32(self) -> (f32, f32, f32) {
        (
            self.0 as f32 / 255.0,
            self.1 as f32 / 255.0,
            self.2 as f32 / 255.0,
        )
    }

    #[inline]
    fn para_rgba_f32(self, alfa: f32) -> (f32, f32, f32, f32) {
        (
            self.0 as f32 / 255.0,
            self.1 as f32 / 255.0,
            self.2 as f32 / 255.0,
            alfa.clamp(0.0, 1.0),
        )
    }

    #[inline]
    fn para_hex_u32(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | (self.2 as u32)
    }

    #[inline]
    fn misturar(self, outra: Rgb, fator: f32) -> Rgb {
        let t = fator.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        (
            (self.0 as f32 * inv + outra.0 as f32 * t).round() as u8,
            (self.1 as f32 * inv + outra.1 as f32 * t).round() as u8,
            (self.2 as f32 * inv + outra.2 as f32 * t).round() as u8,
        )
    }

    #[cfg(feature = "egui")]
    #[inline]
    fn para_color32(self) -> egui::Color32 {
        egui::Color32::from_rgb(self.0, self.1, self.2)
    }

    #[cfg(feature = "egui")]
    #[inline]
    fn para_color32_alfa(self, alfa: u8) -> egui::Color32 {
        egui::Color32::from_rgba_unmultiplied(self.0, self.1, self.2, alfa)
    }
}

/// Escolhe texto escuro ou branco conforme o brilho do fundo, para ficar sempre legível.
pub fn texto_sobre(fundo: Rgb) -> Rgb {
    let brilho = 0.299 * fundo.0 as f32 + 0.587 * fundo.1 as f32 + 0.114 * fundo.2 as f32;
    if brilho > 160.0 {
        paleta::TEXTO_ESCURO
    } else {
        paleta::BRANCO_PURO
    }
}

/// Converte uma cor para o formato CSS `#rrggbb`.
pub fn para_hex_css(cor: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", cor.0, cor.1, cor.2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoTema {
    Claro,
    Escuro,
    Sistema,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tema {
    pub modo: ModoTema,
    pub fundo_janela: Rgb,
    pub fundo_cartao: Rgb,
    pub fundo_texto: Rgb,
    pub barra_titulo: Rgb,
    pub popover: Rgb,
    pub borda: Rgb,
    pub separador: Rgb,
    pub texto_principal: Rgb,
    pub texto_secundario: Rgb,
    pub texto_desativado: Rgb,
    pub destaque: Rgb,
    pub destaque_hover: Rgb,
    pub destaque_clique: Rgb,
    pub sucesso: Rgb,
    pub aviso: Rgb,
    pub perigo: Rgb,
    pub raio_widget: u8,
    pub raio_janela: u8,
}

impl Tema {
    pub const CLARO: Self = Self {
        modo: ModoTema::Claro,
        fundo_janela: paleta::JANELA_FUNDO_CLARO,
        fundo_cartao: paleta::CARTAO_CLARO,
        fundo_texto: paleta::BRANCO_PURO,
        barra_titulo: paleta::BARRA_TITULO_CLARA,
        popover: paleta::BRANCO_PURO,
        borda: paleta::BORDA_CLARA,
        separador: paleta::SEPARADOR_CLARO,
        texto_principal: paleta::TEXTO_ESCURO,
        texto_secundario: paleta::TEXTO_SECUNDARIO_CLARO,
        texto_desativado: paleta::TEXTO_DESATIVADO_CLARO,
        destaque: paleta::AZUL_GTK,
        destaque_hover: paleta::AZUL_HOVER,
        destaque_clique: paleta::AZUL_CLIQUE,
        sucesso: paleta::VERDE_GTK,
        aviso: paleta::LARANJA_GTK,
        perigo: paleta::VERMELHO_GTK,
        raio_widget: 6,
        raio_janela: 12,
    };

    pub const ESCURO: Self = Self {
        modo: ModoTema::Escuro,
        fundo_janela: paleta::JANELA_FUNDO_ESCURO,
        fundo_cartao: paleta::CARTAO_ESCURO,
        fundo_texto: paleta::FUNDO_ESCURO,
        barra_titulo: paleta::BARRA_TITULO_ESCURA,
        popover: paleta::POPOVER_ESCURO,
        borda: paleta::BORDA_ESCURA,
        separador: paleta::SEPARADOR_ESCURO,
        texto_principal: paleta::BRANCO_PURO,
        texto_secundario: paleta::TEXTO_SECUNDARIO_ESCURO,
        texto_desativado: paleta::TEXTO_DESATIVADO_ESCURO,
        destaque: paleta::AZUL_GTK,
        destaque_hover: paleta::AZUL_HOVER,
        destaque_clique: paleta::AZUL_CLIQUE,
        sucesso: paleta::VERDE_GTK,
        aviso: paleta::LARANJA_GTK,
        perigo: paleta::VERMELHO_GTK,
        raio_widget: 6,
        raio_janela: 12,
    };

    pub const SISTEMA: Self = Self {
        modo: ModoTema::Sistema,
        fundo_janela: (245, 245, 244),
        fundo_cartao: paleta::CARTAO_CLARO,
        fundo_texto: paleta::BRANCO_PURO,
        barra_titulo: (44, 44, 44),
        popover: paleta::BRANCO_PURO,
        borda: paleta::BORDA_CLARA,
        separador: paleta::SEPARADOR_CLARO,
        texto_principal: paleta::TEXTO_ESCURO,
        texto_secundario: paleta::TEXTO_SECUNDARIO_CLARO,
        texto_desativado: paleta::TEXTO_DESATIVADO_CLARO,
        destaque: paleta::AZUL_GTK,
        destaque_hover: paleta::AZUL_HOVER,
        destaque_clique: paleta::AZUL_CLIQUE,
        sucesso: paleta::TANGO_CAMALEAO_ESCURO,
        aviso: paleta::TANGO_LARANJA,
        perigo: paleta::TANGO_ESCARLATE,
        raio_widget: 4,
        raio_janela: 6,
    };

    #[inline]
    pub const fn obter(modo: ModoTema) -> Self {
        match modo {
            ModoTema::Claro => Self::CLARO,
            ModoTema::Escuro => Self::ESCURO,
            ModoTema::Sistema => Self::SISTEMA,
        }
    }

    /// Calcula as 3 variações de fundo de botão (inativo, hover, ativo).
    #[inline]
    pub fn estados_botao(&self) -> (Rgb, Rgb, Rgb) {
        let inativo = self.fundo_cartao.misturar(self.borda, 0.25);
        let hover = self.fundo_cartao.misturar(self.borda, 0.45);
        let ativo = self.fundo_cartao.misturar(self.borda, 0.65);
        (inativo, hover, ativo)
    }

    /// Permite sobrescrever a cor de destaque mantendo a harmonia hover/clique.
    pub fn com_destaque(mut self, cor: Rgb) -> Self {
        self.destaque = cor;
        self.destaque_hover = cor.misturar(paleta::BRANCO_PURO, 0.12);
        self.destaque_clique = cor.misturar(paleta::ESCURO_5, 0.20);
        self
    }
}

/// Preferências fornecidas por cada aplicação cliente para herdar a identidade base universal
/// sem acoplamento a um único programa ou ambiente de trabalho.
#[derive(Debug, Clone)]
pub struct PreferenciasApp {
    pub titulo_aplicacao: String,
    pub modo_tema: ModoTema,
    pub tamanho_fonte_base: f32,
    pub tamanho_fonte_mono: f32,
    pub tamanho_fonte_cabecalho: f32,
    pub raio_widget_override: Option<u8>,
    pub destaque_override: Option<Rgb>,
    pub densidade_espacamento: f32,
}

impl Default for PreferenciasApp {
    fn default() -> Self {
        Self {
            titulo_aplicacao: String::from("Aplicação"),
            modo_tema: ModoTema::Claro,
            tamanho_fonte_base: 14.0,
            tamanho_fonte_mono: 13.0,
            tamanho_fonte_cabecalho: 19.0,
            raio_widget_override: None,
            destaque_override: None,
            densidade_espacamento: 1.0,
        }
    }
}

impl PreferenciasApp {
    pub fn new(titulo: impl Into<String>) -> Self {
        Self {
            titulo_aplicacao: titulo.into(),
            ..Default::default()
        }
    }

    pub fn resolver_tema(&self) -> Tema {
        let mut tema = Tema::obter(self.modo_tema);
        if let Some(cor) = self.destaque_override {
            tema = tema.com_destaque(cor);
        }
        if let Some(raio) = self.raio_widget_override {
            tema.raio_widget = raio;
        }
        tema
    }
}

pub mod paleta {
    use super::Rgb;

    // --- Azuis base ---
    pub const AZUL_GTK: Rgb = (53, 132, 228); // #3584e4
    pub const AZUL_HOVER: Rgb = (67, 141, 230); // #438de6
    pub const AZUL_CLIQUE: Rgb = (28, 109, 208); // #1c6dd0
    pub const AZUL_ESCURO: Rgb = (24, 78, 145); // #184e91

    // --- Verdes e avisos base ---
    pub const VERDE_GTK: Rgb = (46, 194, 126); // #2ec27e
    pub const VERDE_ESCURO: Rgb = (30, 126, 82); // #1e7e52
    pub const AMARELO_GTK: Rgb = (246, 211, 45); // #f6d32d
    pub const LARANJA_GTK: Rgb = (255, 120, 0); // #ff7800

    // --- Vermelhos e neutros base ---
    pub const VERMELHO_GTK: Rgb = (224, 27, 36); // #e01b24
    pub const VERMELHO_ESCURO: Rgb = (150, 18, 24); // #961218
    pub const BRANCO_PURO: Rgb = (255, 255, 255); // #ffffff
    pub const TEXTO_CLARO: Rgb = (225, 225, 225); // #e1e1e1

    // --- Cinzentos e fundos base ---
    pub const CINZENTO_CLARO: Rgb = (154, 153, 150); // #9a9996
    pub const CINZENTO_MEDIO: Rgb = (94, 92, 100); // #5e5c64
    pub const FUNDO_ESCURO: Rgb = (30, 30, 30); // #1e1e1e
    pub const PRETO_SUAVE: Rgb = (20, 20, 22); // #141416
    pub const FUNDO_CLARO: Rgb = (246, 245, 244); // #f6f5f4
    pub const TEXTO_ESCURO: Rgb = (36, 36, 36); // #242424

    // --- Paleta Adwaita / GNOME HIG ---
    pub const AZUL_1: Rgb = (153, 193, 241);
    pub const AZUL_2: Rgb = (98, 160, 234);
    pub const AZUL_5: Rgb = (26, 95, 180);
    pub const VERDE_1: Rgb = (143, 240, 164);
    pub const VERDE_2: Rgb = (87, 227, 137);
    pub const VERDE_4: Rgb = (38, 162, 105);
    pub const AMARELO_1: Rgb = (249, 240, 107);
    pub const AMARELO_2: Rgb = (248, 228, 92);
    pub const AMARELO_4: Rgb = (229, 165, 10);
    pub const AMARELO_5: Rgb = (181, 131, 90);
    pub const LARANJA_1: Rgb = (255, 190, 111);
    pub const LARANJA_2: Rgb = (255, 163, 72);
    pub const LARANJA_4: Rgb = (230, 97, 0);
    pub const LARANJA_5: Rgb = (198, 70, 0);
    pub const VERMELHO_1: Rgb = (246, 97, 81);
    pub const VERMELHO_2: Rgb = (237, 51, 59);
    pub const VERMELHO_4: Rgb = (192, 28, 40);
    pub const VERMELHO_5: Rgb = (165, 29, 36);
    pub const ROXO_1: Rgb = (220, 138, 221);
    pub const ROXO_2: Rgb = (192, 97, 203);
    pub const ROXO_3: Rgb = (145, 65, 172);
    pub const ROXO_4: Rgb = (129, 61, 156);
    pub const ROXO_5: Rgb = (97, 53, 131);
    pub const CASTANHO_1: Rgb = (205, 171, 143);
    pub const CASTANHO_2: Rgb = (181, 131, 90);
    pub const CASTANHO_3: Rgb = (152, 106, 68);
    pub const CASTANHO_4: Rgb = (134, 94, 60);
    pub const CASTANHO_5: Rgb = (99, 69, 44);
    pub const CLARO_3: Rgb = (222, 221, 218);
    pub const CLARO_4: Rgb = (192, 191, 188);
    pub const ESCURO_1: Rgb = (119, 118, 123);
    pub const ESCURO_3: Rgb = (61, 56, 70);
    pub const ESCURO_4: Rgb = (36, 31, 49);
    pub const ESCURO_5: Rgb = (0, 0, 0);

    // --- Superfícies, bordas e widgets ---
    pub const JANELA_FUNDO_CLARO: Rgb = (250, 250, 250);
    pub const JANELA_FUNDO_ESCURO: Rgb = (36, 36, 36);
    pub const BARRA_TITULO_CLARA: Rgb = (235, 235, 235);
    pub const BARRA_TITULO_ESCURA: Rgb = (48, 48, 48);
    pub const CARTAO_CLARO: Rgb = (255, 255, 255);
    pub const CARTAO_ESCURO: Rgb = (48, 48, 48);
    pub const POPOVER_ESCURO: Rgb = (56, 56, 56);
    pub const BORDA_CLARA: Rgb = (205, 199, 194);
    pub const BORDA_ESCURA: Rgb = (69, 69, 69);
    pub const SEPARADOR_CLARO: Rgb = (225, 222, 219);
    pub const SEPARADOR_ESCURO: Rgb = (60, 60, 60);
    pub const TEXTO_SECUNDARIO_CLARO: Rgb = (94, 92, 100);
    pub const TEXTO_SECUNDARIO_ESCURO: Rgb = (154, 153, 150);
    pub const TEXTO_DESATIVADO_CLARO: Rgb = (146, 149, 149);
    pub const TEXTO_DESATIVADO_ESCURO: Rgb = (104, 104, 104);

    // --- Temas clássicos ---
    pub const TANGO_CEU_CLARO: Rgb = (114, 159, 207);
    pub const TANGO_CEU_MEDIO: Rgb = (52, 101, 164);
    pub const TANGO_CEU_ESCURO: Rgb = (32, 74, 135);
    pub const TANGO_CAMALEAO_CLARO: Rgb = (138, 226, 52);
    pub const TANGO_CAMALEAO_MEDIO: Rgb = (115, 210, 22);
    pub const TANGO_CAMALEAO_ESCURO: Rgb = (78, 154, 6);
    pub const TANGO_MANTEIGA: Rgb = (252, 233, 79);
    pub const TANGO_LARANJA: Rgb = (252, 175, 62);
    pub const TANGO_ESCARLATE: Rgb = (239, 41, 41);
    pub const TANGO_AMEIXA: Rgb = (173, 127, 168);
    pub const CLEARLOOKS_CINZA: Rgb = (237, 236, 235);
    pub const CLEARLOOKS_AZUL_SEL: Rgb = (134, 171, 217);
    pub const RALEIGH_CINZA: Rgb = (220, 218, 213);
    pub const UBUNTU_LARANJA: Rgb = (233, 84, 32);
    pub const UBUNTU_BERINGELA: Rgb = (119, 33, 111);
}
