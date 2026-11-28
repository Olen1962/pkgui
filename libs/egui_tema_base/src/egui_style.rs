use egui::style::{ScrollStyle, Selection, WidgetVisuals, Widgets};
use egui::{CornerRadius, FontId, Margin, Stroke, TextStyle, Visuals};

use crate::{texto_sobre, CorExt, ModoTema, PreferenciasApp, Tema};

/// Aplica o estilo universal inspirado em estética limpa/Adwaita a qualquer `egui::Context`.
///
/// Sem acoplamento a GTK4, XFCE ou nomes de aplicação específicos.
pub fn aplicar_estilo_universal(ctx: &egui::Context, prefs: &PreferenciasApp) {
    let tema = prefs.resolver_tema();
    let mut style = (*ctx.style()).clone();

    style.visuals = construir_visuals(&tema);

    let d = prefs.densidade_espacamento.clamp(0.8, 1.5);
    style.spacing.item_spacing = egui::vec2(10.0 * d, 10.0 * d);
    style.spacing.button_padding = egui::vec2(16.0 * d, 8.0 * d);
    style.spacing.window_margin = Margin::same((18.0 * d).round() as i8);
    style.spacing.menu_margin = Margin::same((10.0 * d).round() as i8);
    style.spacing.indent = 20.0 * d;
    style.spacing.interact_size = egui::vec2(44.0, 32.0 * d);

    style.spacing.scroll = ScrollStyle {
        floating: true,
        bar_width: 7.0,
        handle_min_length: 28.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 3.0,
        floating_width: 5.0,
        floating_allocated_width: 0.0,
        ..ScrollStyle::default()
    };

    style.text_styles.insert(
        TextStyle::Body,
        FontId::proportional(prefs.tamanho_fonte_base),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::proportional(prefs.tamanho_fonte_base),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::proportional((prefs.tamanho_fonte_base - 2.0).max(10.0)),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::proportional(prefs.tamanho_fonte_cabecalho),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::monospace(prefs.tamanho_fonte_mono),
    );

    ctx.set_style(style);
}

/// Constrói `egui::Visuals` diretamente a partir de [`Tema`].
pub fn construir_visuals(tema: &Tema) -> Visuals {
    let escuro = matches!(tema.modo, ModoTema::Escuro);
    let mut visuals = if escuro {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    let (btn_inativo, btn_hover, btn_ativo) = tema.estados_botao();
    let raio_w = CornerRadius::same(tema.raio_widget);
    let raio_jan = CornerRadius::same(tema.raio_janela);

    visuals.dark_mode = escuro;
    visuals.override_text_color = Some(tema.texto_principal.para_color32());
    visuals.panel_fill = tema.fundo_janela.para_color32();
    visuals.window_fill = tema.fundo_cartao.para_color32();
    visuals.faint_bg_color = tema.fundo_cartao.misturar(tema.fundo_janela, 0.5).para_color32();
    visuals.extreme_bg_color = tema.fundo_texto.para_color32();
    visuals.code_bg_color = tema.fundo_texto.para_color32();
    visuals.warn_fg_color = tema.aviso.para_color32();
    visuals.error_fg_color = tema.perigo.para_color32();

    visuals.window_corner_radius = raio_jan;
    visuals.menu_corner_radius = raio_w;
    visuals.window_stroke = Stroke::new(1.0_f32, tema.borda.para_color32());
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: egui::Color32::from_black_alpha(if escuro { 95 } else { 32 }),
    };

    visuals.selection = Selection {
        bg_fill: tema.destaque.para_color32(),
        stroke: Stroke::new(1.0_f32, texto_sobre(tema.destaque).para_color32()),
    };

    visuals.widgets = Widgets {
        noninteractive: WidgetVisuals {
            bg_fill: tema.fundo_cartao.para_color32(),
            weak_bg_fill: tema.fundo_janela.para_color32(),
            bg_stroke: Stroke::new(1.0_f32, tema.separador.para_color32()),
            corner_radius: raio_w,
            fg_stroke: Stroke::new(1.0_f32, tema.texto_secundario.para_color32()),
            expansion: 0.0_f32,
        },
        inactive: WidgetVisuals {
            bg_fill: btn_inativo.para_color32(),
            weak_bg_fill: tema.fundo_cartao.para_color32(),
            bg_stroke: Stroke::new(1.0_f32, tema.borda.para_color32()),
            corner_radius: raio_w,
            fg_stroke: Stroke::new(1.0_f32, tema.texto_principal.para_color32()),
            expansion: 0.0_f32,
        },
        hovered: WidgetVisuals {
            bg_fill: btn_hover.para_color32(),
            weak_bg_fill: btn_hover.para_color32(),
            bg_stroke: Stroke::new(1.0_f32, tema.destaque_hover.para_color32()),
            corner_radius: raio_w,
            fg_stroke: Stroke::new(1.0_f32, tema.texto_principal.para_color32()),
            expansion: 0.5_f32,
        },
        active: WidgetVisuals {
            bg_fill: btn_ativo.para_color32(),
            weak_bg_fill: btn_ativo.para_color32(),
            bg_stroke: Stroke::new(1.5_f32, tema.destaque_clique.para_color32()),
            corner_radius: raio_w,
            fg_stroke: Stroke::new(1.0_f32, tema.texto_principal.para_color32()),
            expansion: 0.0_f32,
        },
        open: WidgetVisuals {
            bg_fill: tema.popover.para_color32(),
            weak_bg_fill: tema.popover.para_color32(),
            bg_stroke: Stroke::new(1.0_f32, tema.destaque.para_color32()),
            corner_radius: raio_w,
            fg_stroke: Stroke::new(1.0_f32, tema.texto_principal.para_color32()),
            expansion: 0.0_f32,
        },
    };

    visuals
}

/// Helper para botões de ação primária (`suggested-action`) sem acoplamento à app.
pub fn botao_destaque(ui: &mut egui::Ui, tema: &Tema, rotulo: &str) -> egui::Response {
    let texto = texto_sobre(tema.destaque).para_color32();
    let btn = egui::Button::new(egui::RichText::new(rotulo).color(texto))
        .fill(tema.destaque.para_color32())
        .stroke(Stroke::new(1.0_f32, tema.destaque_clique.para_color32()))
        .corner_radius(CornerRadius::same(tema.raio_widget));
    ui.add(btn)
}

/// Helper para botões de ação destrutiva (`destructive-action`).
pub fn botao_perigo(ui: &mut egui::Ui, tema: &Tema, rotulo: &str) -> egui::Response {
    let texto = texto_sobre(tema.perigo).para_color32();
    let btn = egui::Button::new(egui::RichText::new(rotulo).color(texto))
        .fill(tema.perigo.para_color32())
        .stroke(Stroke::new(1.0_f32, tema.perigo.para_color32()))
        .corner_radius(CornerRadius::same(tema.raio_widget));
    ui.add(btn)
}

/// Helper para botões neutros estilo Adwaita.
pub fn botao_neutro(ui: &mut egui::Ui, tema: &Tema, rotulo: &str) -> egui::Response {
    let (inativo, _, _) = tema.estados_botao();
    let btn = egui::Button::new(
        egui::RichText::new(rotulo).color(tema.texto_principal.para_color32()),
    )
    .fill(inativo.para_color32())
    .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
    .corner_radius(CornerRadius::same(tema.raio_widget));
    ui.add(btn)
}

/// Linha divisória subtil (`1px`) entre registos de um `boxed-list`.
pub fn linha_separadora(ui: &mut egui::Ui, tema: &Tema) {
    let width = ui.available_width().max(1.0_f32);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0_f32), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.center().y),
            egui::pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, tema.separador.para_color32()),
    );
}

/// Cartão de superfície única estilo Adwaita (`boxed-list`).
pub fn cartao_frame(tema: &Tema) -> egui::Frame {
    egui::Frame::NONE
        .fill(tema.fundo_cartao.para_color32())
        .stroke(Stroke::new(1.0_f32, tema.borda.para_color32()))
        .corner_radius(CornerRadius::same(tema.raio_janela))
        .inner_margin(Margin::same(16))
}
