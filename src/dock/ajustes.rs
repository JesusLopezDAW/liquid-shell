//! Panel de Configuración: a la izquierda, los apartados (`PAGINAS`); a la derecha, el abierto. El
//! último, Consumo, lleva un medidor de lo que gasta liquid-shell en ese momento.
//!
//! Todos los apartados comparten el alto del más largo: el panel no da saltos al cambiar.
//!
//! Se dibuja en la misma ventana emergente que los demás paneles. Los cambios se aplican al
//! momento y se guardan en `%APPDATA%\liquid-shell\ajustes.txt`.

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1RenderTarget, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::Interface;
use windows_numerics::Vector2;

use super::{CC_GAP, Dock, Hit, PANEL_PAD, PANEL_RADIUS, PanelKind};
use crate::config::{IslaMax, Tema};
use crate::gfx::{self, color, hex, ink};

pub const TIMER_METER: usize = 11;

/// Interruptores del panel.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Opt {
    Inicio,
    InicioPropio,
    Atajo,
    TeclaWin,
    Cascada,
    Escritorios,
    Isla,
    Sistema,
    Claude,
    Productividad,
    Animaciones,
    Lupa,
    Widgets,
    Rueda,
    /// Mostrar en el dock el widget de la cuenta n (Configuración › Cuentas).
    Cuenta(u8),
    /// El widget n del escritorio.
    Widget(u8),
}

/// Selectores de varias opciones.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Seg {
    IslaMax,
    IslaForma,
    Tema,
    Idioma,
    Refresco,
    /// Apartado abierto.
    Pagina,
    /// Cristal de los widgets y tamaño del widget n.
    Cristal,
    Tamano(u8),
    /// En qué pantalla sale el dock / la isla (0 = todas).
    DockPant,
    IslaPant,
}

// Medidas (lógicas, rejilla de 4).
/// Barra lateral con los apartados y, a su derecha, el contenido del abierto.
const LATERAL_W: f32 = 184.0;
const CONT_W: f32 = 416.0;
const COL_GAP: f32 = 16.0;
pub const SETTINGS_W: f32 = PANEL_PAD * 2.0 + LATERAL_W + COL_GAP + CONT_W;
const TITLE_H: f32 = 32.0;
/// Cabecera de cada lado: «Configuración» y el nombre del apartado.
const CAB_H: f32 = 36.0;
const ROW_H: f32 = 40.0;
/// Fila con un selector.
const FILA_H: f32 = 44.0;
const PAG_H: f32 = 36.0;
const SEG_H: f32 = 32.0;
const CARD_R: f32 = 14.0;
/// Línea de explicación al pie de una tarjeta.
const NOTA_H: f32 = 24.0;

/// (símbolo, color, nombre)
const PAGINAS: [(char, u32, &str); 7] = [
    ('\u{E790}', 0xBF5AF2, "Apariencia"),
    ('\u{E90E}', 0x0A84FF, "Dock"),
    ('\u{E80F}', 0x30B0C7, "Inicio"),
    ('\u{E7F4}', 0x5E5CE6, "Dynamic Island"),
    ('\u{E80A}', 0xFF375F, "Widgets"),
    ('\u{E8BD}', 0xD97757, "Claude y cuentas"),
    ('\u{E9D9}', 0x34C759, "Consumo"),
];
pub const PAG_WIDGETS: usize = 4;

/// Alto de una tarjeta sin título con `n` filas de interruptor.
const fn h_filas(n: usize) -> f32 {
    n as f32 * ROW_H + 8.0
}
const H_ISLA: f32 = FILA_H * 2.0 + 26.0 + SEG_H + NOTA_H + 12.0;
const H_MEDIDOR: f32 = 14.0 + 60.0 + NOTA_H + 12.0;

/// Tarjeta de cuentas: una fila por cuenta y los botones para añadir.
fn h_cuentas(n: usize) -> f32 {
    TITLE_H + n.max(1) as f32 * ROW_H + 8.0 + 32.0 + 14.0
}

/// Alto del contenido de un apartado con `n` cuentas.
fn h_pagina(p: usize, n: usize) -> f32 {
    let tarjetas: &[f32] = match p {
        0 => &[FILA_H * 3.0 + 8.0, h_filas(1)],
        1 => &[h_filas(2), h_filas(3), FILA_H + 8.0 + NOTA_H],
        2 => &[h_filas(4)],
        3 => &[h_filas(1), H_ISLA],
        PAG_WIDGETS => &[h_filas(1), h_filas(3), FILA_H + 8.0 + NOTA_H, 56.0],
        5 => &[h_filas(2), h_cuentas(n)],
        _ => &[FILA_H + 8.0, H_MEDIDOR],
    };
    tarjetas.iter().sum::<f32>() + CC_GAP * (tarjetas.len() - 1) as f32
}

/// Alto de las dos columnas.
fn h_cuerpo(n: usize) -> f32 {
    let lateral = CAB_H + PAGINAS.len() as f32 * PAG_H + 40.0;
    (0..PAGINAS.len()).map(|p| CAB_H + h_pagina(p, n)).fold(lateral, f32::max)
}

pub fn settings_h(n: usize, novedades: usize) -> f32 {
    PANEL_PAD + h_novedades(novedades) + h_cuerpo(n) + PANEL_PAD
}

/// Tarjeta de versión nueva (arriba, a todo el ancho): título, hasta 4 líneas de notas y el botón.
const NOTAS_MAX: usize = 4;
fn h_novedades(lineas: usize) -> f32 {
    if lineas == 0 { 0.0 } else { TITLE_H + lineas.min(NOTAS_MAX) as f32 * 18.0 + 14.0 + CC_GAP }
}

/// Número con coma decimal, como se escribe en español.
fn dec(v: f32, n: usize) -> String {
    format!("{v:.n$}").replace('.', ",")
}

fn duracion(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    if h >= 24 {
        format!("{} d {} h", h / 24, h % 24)
    } else if h > 0 {
        format!("{h} h {m} min")
    } else {
        format!("{m} min")
    }
}

impl Dock {
    // -----------------------------------------------------------------------------------------
    // Aplicar ajustes
    // -----------------------------------------------------------------------------------------

    /// Tema efectivo (resuelve "Automático" con el modo de Windows) y velos del cristal.
    pub fn apply_theme(&mut self) {
        let light = match self.cfg.tema {
            Tema::Oscuro => false,
            Tema::Claro => true,
            Tema::Auto => crate::config::windows_light(),
        };
        gfx::set_acento(gfx::ACENTOS[self.cfg.acento]);
        if light == gfx::is_light() && self.theme_applied {
            return;
        }
        self.theme_applied = true;
        gfx::set_light(light);
        self.glass.apply_theme();
        for p in self.pantallas.iter().flatten() {
            p.glass.apply_theme();
        }
        self.panel.glass.apply_theme();
        self.tip.glass.apply_theme();
        crate::menu::apply_theme();
        self.widgets_repintar();
        self.invalidate_todas();
        if self.panel.visible() {
            self.draw_panel();
        }
    }

    /// Lo que depende de los ajustes, tras cambiar alguno.
    fn apply_settings(&mut self) {
        crate::config::save_ajustes(&self.cfg);
        crate::claude::set_enabled(self.cfg.claude);
        if !self.cfg.claude {
            self.claude = None;
            self.activity.sessions.clear();
        } else {
            self.claude = self.claude_shared.lock().ok().and_then(|g| g.clone());
            self.activity = self.activity_shared.lock().map(|g| g.clone()).unwrap_or_default();
        }
        unsafe {
            SetTimer(Some(self.main_hwnd), super::TIMER_SYS, self.cfg.refresco * 1000, None);
        }
        self.registrar_atajo();
        self.rebuild_items();
        // Pantallas: crea o quita docks e islas y aplica la isla a todas.
        self.rehacer_pantallas();
        self.widgets_aplicar();
        self.usar_panel();
        self.apply_theme();
    }

    // -----------------------------------------------------------------------------------------
    // Abrir y medir
    // -----------------------------------------------------------------------------------------

    /// Abre la Configuración encima del elemento `i` del dock (o centrada si no hay).
    pub fn open_settings(&mut self, i: usize) {
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Settings) {
            return;
        }
        self.panel.hide();
        self.cuenta = crate::cuenta::leer();
        self.cuentas = crate::cuentas::buscar();
        self.usos = crate::cuentas::USOS.lock().map(|g| g.clone()).unwrap_or_default();
        self.logout_confirm = false;
        self.sw.clear();
        self.segs.clear();
        self.switches_step(0.0);
        self.medidor.reset();
        self.lectura = self.medidor.leer();
        crate::medidor::gpu_start();
        self.open_panel(PanelKind::Settings, i);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_METER, 1000, None);
        }
    }

    /// Cada segundo con la Configuración abierta: medidor.
    pub fn meter_tick(&mut self) {
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Settings) {
            self.lectura = self.medidor.leer();
            self.draw_panel();
        } else {
            crate::medidor::gpu_stop();
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_METER);
            }
        }
    }

    /// Opción elegida de cada selector.
    fn seg_index(&self, seg: Seg) -> usize {
        match seg {
            Seg::IslaMax => match self.cfg.isla_max {
                IslaMax::Esconder => 0,
                IslaMax::Rayita => 1,
                IslaMax::Visible => 2,
            },
            Seg::IslaForma => usize::from(self.cfg.isla_flotante),
            Seg::Tema => match self.cfg.tema {
                Tema::Oscuro => 0,
                Tema::Claro => 1,
                Tema::Auto => 2,
            },
            Seg::Idioma => self.cfg.idioma,
            Seg::Pagina => self.aj_pagina,
            Seg::Cristal => self.cfg.cristal,
            Seg::Tamano(i) => self.widget_tamano(i as usize),
            Seg::Refresco => match self.cfg.refresco {
                5 => 1,
                10 => 2,
                _ => 0,
            },
            Seg::DockPant => (self.cfg.dock_pantalla as usize).min(self.n_monitores),
            Seg::IslaPant => (self.cfg.isla_pantalla as usize).min(self.n_monitores),
        }
    }

    /// Avanza los muelles de interruptores y selectores. Devuelve `true` si alguno se mueve.
    /// Muelles de Apple: la burbuja viaja con 0,5 s y algo de rebote; el pomo, 0,4 s.
    pub fn switches_step(&mut self, dt: f32) -> bool {
        let anim = self.cfg.animaciones;
        let mut moving = false;
        let mut opts = vec![Opt::Inicio, Opt::InicioPropio, Opt::Atajo, Opt::TeclaWin, Opt::Cascada, Opt::Escritorios, Opt::Isla, Opt::Sistema, Opt::Claude, Opt::Productividad, Opt::Animaciones, Opt::Lupa, Opt::Widgets, Opt::Rueda, Opt::Widget(0), Opt::Widget(1), Opt::Widget(2)];
        opts.extend((0..self.cuentas.len().min(255)).map(|i| Opt::Cuenta(i as u8)));
        for o in opts {
            let target = if self.opt_value(o) { 1.0 } else { 0.0 };
            let (p, l) = self.sw.entry(o).or_insert((gfx::Muelle::apple(target, 0.4, 0.15, 0.002), gfx::Muelle::apple(0.0, 0.35, 0.15, 0.002)));
            if p.o != target {
                // Al cambiar, el pomo se vuelve lente (crece y se hace de cristal) mientras viaja.
                p.o = target;
                l.o = 1.0;
            }
            if !anim {
                p.fijar(target);
                l.fijar(0.0);
                continue;
            }
            if l.o == 1.0 && (p.o - p.v).abs() < 0.2 {
                l.o = 0.0;
            }
            moving |= p.paso(dt) | l.paso(dt);
        }
        for seg in [Seg::IslaMax, Seg::IslaForma, Seg::Tema, Seg::Idioma, Seg::Refresco, Seg::DockPant, Seg::IslaPant, Seg::Pagina, Seg::Cristal, Seg::Tamano(0), Seg::Tamano(1), Seg::Tamano(2)] {
            let target = self.seg_index(seg) as f32;
            let x = self.segs.entry(seg).or_insert(gfx::Muelle::apple(target, 0.5, 0.2, 0.002));
            x.o = target;
            if !anim {
                x.fijar(target);
                continue;
            }
            moving |= x.paso(dt);
        }
        moving
    }

    fn opt_value(&self, o: Opt) -> bool {
        match o {
            Opt::Inicio => self.cfg.inicio,
            Opt::InicioPropio => self.cfg.inicio_propio,
            Opt::Atajo => self.cfg.atajo,
            Opt::TeclaWin => self.cfg.tecla_win,
            Opt::Cascada => self.cfg.cascada,
            Opt::Escritorios => self.cfg.escritorios,
            Opt::Isla => self.cfg.isla,
            Opt::Sistema => self.cfg.sistema,
            Opt::Claude => self.cfg.claude,
            Opt::Productividad => self.cfg.productividad,
            Opt::Animaciones => self.cfg.animaciones,
            Opt::Lupa => self.cfg.lupa,
            Opt::Widgets => self.cfg.widgets,
            Opt::Rueda => self.cfg.rueda,
            Opt::Cuenta(i) => self.cuentas.get(i as usize).is_some_and(|c| c.visible),
            Opt::Widget(i) => self.wid_guardado[i as usize].puesto,
        }
    }

    // -----------------------------------------------------------------------------------------
    // Clics
    // -----------------------------------------------------------------------------------------

    pub(super) fn settings_action(&mut self, h: Hit) {
        if !matches!(h, Hit::AccLogout) {
            self.logout_confirm = false;
        }
        match h {
            Hit::Opt(o) => {
                match o {
                    Opt::Inicio => self.cfg.inicio = !self.cfg.inicio,
                    Opt::InicioPropio => self.cfg.inicio_propio = !self.cfg.inicio_propio,
                    Opt::Atajo => self.cfg.atajo = !self.cfg.atajo,
                    Opt::TeclaWin => self.cfg.tecla_win = !self.cfg.tecla_win,
                    Opt::Cascada => self.cfg.cascada = !self.cfg.cascada,
                    Opt::Escritorios => self.cfg.escritorios = !self.cfg.escritorios,
                    Opt::Isla => self.cfg.isla = !self.cfg.isla,
                    Opt::Sistema => self.cfg.sistema = !self.cfg.sistema,
                    Opt::Claude => self.cfg.claude = !self.cfg.claude,
                    Opt::Productividad => self.cfg.productividad = !self.cfg.productividad,
                    Opt::Animaciones => self.cfg.animaciones = !self.cfg.animaciones,
                    Opt::Lupa => self.cfg.lupa = !self.cfg.lupa,
                    Opt::Widgets => self.cfg.widgets = !self.cfg.widgets,
                    Opt::Rueda => self.cfg.rueda = !self.cfg.rueda,
                    Opt::Widget(i) => self.widget_cambiar(i as usize),
                    Opt::Cuenta(i) => {
                        if let Some(c) = self.cuentas.get_mut(i as usize) {
                            c.visible = !c.visible;
                        }
                        crate::cuentas::guardar(&self.cuentas);
                    }
                }
                self.apply_settings();
            }
            Hit::Acento(n) => {
                self.cfg.acento = n;
                self.apply_settings();
                self.invalidate_todas();
                self.widgets_repintar();
            }
            Hit::Seg(Seg::IslaMax, n) => {
                self.cfg.isla_max = [IslaMax::Esconder, IslaMax::Rayita, IslaMax::Visible][n.min(2)];
                self.apply_settings();
            }
            Hit::Seg(Seg::IslaForma, n) => {
                self.cfg.isla_flotante = n == 1;
                self.apply_settings();
            }
            Hit::Seg(Seg::Tema, n) => {
                self.cfg.tema = [Tema::Oscuro, Tema::Claro, Tema::Auto][n.min(2)];
                self.apply_settings();
            }
            Hit::Seg(Seg::Idioma, n) => {
                self.cfg.idioma = n.min(2);
                crate::idioma::elegir(crate::config::IDIOMAS[self.cfg.idioma]);
                self.apply_settings();
                self.invalidate_todas();
                self.widgets_repintar();
            }
            Hit::Seg(Seg::Pagina, n) => self.aj_pagina = n.min(PAGINAS.len() - 1),
            Hit::Seg(Seg::Cristal, n) => {
                self.cfg.cristal = n.min(crate::config::CRISTALES.len() - 1);
                self.apply_settings();
                self.widgets_repintar();
                self.widgets_mirar_fondo();
            }
            Hit::Seg(Seg::Tamano(i), n) => self.widget_poner_tamano(i as usize, n),
            Hit::OrdenarWidgets => self.widgets_en_columna(),
            Hit::Seg(Seg::Refresco, n) => {
                self.cfg.refresco = [2, 5, 10][n.min(2)];
                self.apply_settings();
            }
            Hit::Seg(Seg::DockPant, n) => {
                self.cfg.dock_pantalla = n.min(255) as u8;
                self.apply_settings();
            }
            Hit::Seg(Seg::IslaPant, n) => {
                self.cfg.isla_pantalla = n.min(255) as u8;
                self.apply_settings();
            }
            Hit::AcctColor(i) => {
                // Cada clic en el círculo pasa al siguiente color de la paleta.
                if let Some(c) = self.cuentas.get_mut(i) {
                    let p = &crate::cuentas::PALETA;
                    let k = p.iter().position(|x| *x == c.color).map(|k| (k + 1) % p.len()).unwrap_or(0);
                    c.color = p[k];
                }
                crate::cuentas::guardar(&self.cuentas);
                self.invalidate_todas();
            }
            Hit::Actualizar => {
                use crate::actualizar::Estado;
                let n = match &self.act {
                    Estado::Disponible(n) => Some(n.clone()),
                    // Reintentar: se vuelve a buscar la última versión en otro hilo.
                    Estado::Error(_) => None,
                    _ => return,
                };
                match n {
                    Some(n) => crate::actualizar::instalar(self.main_hwnd, self.act_shared.clone(), n),
                    None => crate::actualizar::reintentar(self.main_hwnd, self.act_shared.clone()),
                }
                self.actualizacion();
            }
            Hit::AddClaude | Hit::AddCodex => {
                self.panel.hide();
                crate::cuentas::anadir(if h == Hit::AddCodex { crate::cuentas::Prov::Codex } else { crate::cuentas::Prov::Claude });
            }
            Hit::AcctLogin(i) | Hit::AcctRename(i) => {
                if let Some(c) = self.cuentas.get(i).cloned() {
                    self.panel.hide();
                    let acc = if matches!(h, Hit::AcctLogin(_)) { crate::cuentas::Accion::Sesion } else { crate::cuentas::Accion::Renombrar };
                    crate::cuentas::terminal(c.prov, &c.dir, acc);
                }
            }
            Hit::AccLogin => {
                self.panel.hide();
                crate::cuenta::terminal("login");
            }
            Hit::AccLogout => {
                if self.logout_confirm {
                    self.logout_confirm = false;
                    self.panel.hide();
                    crate::cuenta::terminal("logout");
                } else {
                    self.logout_confirm = true;
                }
            }
            _ => {}
        }
        // Interruptores y burbujas de los selectores viajan con sus muelles.
        if matches!(h, Hit::Opt(_) | Hit::Seg(..)) {
            self.panel_anim_start();
        }
        if self.panel.visible() {
            self.draw_panel();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Dibujo
    // -----------------------------------------------------------------------------------------

    pub fn draw_settings_panel(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let fg = ink(1.0);
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, pw as f32, ph as f32, PANEL_RADIUS * s, s);
        }
        let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&fg, None) }) else { return };
        let (l, r) = (PANEL_PAD * s, pw as f32 - PANEL_PAD * s);
        let y = self.draw_novedades(&rt, &brush, l, PANEL_PAD * s, r - l);
        self.draw_lateral(&rt, &brush, l, y, h_cuerpo(self.cuentas.len()));

        let (x, w) = (r - CONT_W * s, CONT_W * s);
        let pagina = self.aj_pagina.min(PAGINAS.len() - 1);
        self.label(&rt, &brush, PAGINAS[pagina].2, D2D_RECT_F { left: x + 4.0 * s, top: y, right: r, bottom: y + 26.0 * s }, 17.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
        let y = y + CAB_H * s;
        match pagina {
            0 => self.pag_apariencia(&rt, &brush, x, y, w),
            1 => self.pag_dock(&rt, &brush, x, y, w),
            2 => self.pag_inicio(&rt, &brush, x, y, w),
            3 => self.pag_isla(&rt, &brush, x, y, w),
            PAG_WIDGETS => self.pag_widgets(&rt, &brush, x, y, w),
            5 => self.pag_cuentas(&rt, &brush, x, y, w),
            _ => self.pag_consumo(&rt, &brush, x, y, w),
        }
    }

    /// Los apartados, uno debajo de otro. La burbuja de cristal viaja al elegido.
    fn draw_lateral(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, h: f32) {
        let s = self.scale_dpi;
        let rc = self.card(rt, brush, x, y, LATERAL_W * s, h, "", None);
        let texto = D2D_RECT_F { left: rc.left + 14.0 * s, top: rc.top + 6.0 * s, right: rc.right - 8.0 * s, bottom: rc.top + 30.0 * s };
        self.label(rt, brush, "Configuración", texto, 15.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, ink(1.0));
        let arriba = rc.top + CAB_H * s;
        let fila = |v: f32| D2D_RECT_F { left: rc.left + 6.0 * s, top: arriba + (v * PAG_H + 1.0) * s, right: rc.right - 6.0 * s, bottom: arriba + ((v + 1.0) * PAG_H - 1.0) * s };
        let v = self.segs.get(&Seg::Pagina).map_or(self.aj_pagina as f32, |m| m.v);
        for (i, (g, c, nombre)) in PAGINAS.into_iter().enumerate() {
            let (r, h) = (fila(i as f32), Hit::Seg(Seg::Pagina, i));
            self.hits.push((r, h));
            let rad = (r.bottom - r.top) / 2.0;
            if i != self.aj_pagina && self.panel_hover == Some(h) {
                unsafe {
                    brush.SetColor(&ink(0.06));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: rad, radiusY: rad }, brush);
                }
            }
            if i == 0 {
                gfx::glass_bubble(rt, fila(v), s, 1.0);
            }
            let cerca = (1.0 - (v - i as f32).abs()).clamp(0.0, 1.0);
            let centro = Vector2 { X: r.left + 20.0 * s, Y: (r.top + r.bottom) / 2.0 };
            self.insignia(rt, brush, centro, g, c, 11.0);
            let tr = D2D_RECT_F { left: r.left + 38.0 * s, right: r.right - 6.0 * s, ..r };
            self.label(rt, brush, nombre, tr, 12.5, if cerca > 0.5 { 700 } else { 500 }, DWRITE_TEXT_ALIGNMENT_LEADING, ink(0.72 + 0.28 * cerca));
        }
        let pie = D2D_RECT_F { left: texto.left, top: rc.bottom - 28.0 * s, right: texto.right, bottom: rc.bottom - 10.0 * s };
        self.small(rt, brush, &format!("liquid-shell {}", env!("CARGO_PKG_VERSION")), pie, ink(0.58));
    }

    /// Tarjeta con filas de interruptor. Devuelve la `y` de la siguiente tarjeta.
    fn filas(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, filas: &[(Opt, char, u32, &str, &str, bool)]) -> f32 {
        let s = self.scale_dpi;
        let rc = self.card(rt, brush, x, y, w, h_filas(filas.len()), "", None);
        for (n, &(o, g, c, nombre, sub, on)) in filas.iter().enumerate() {
            self.switch_row(rt, brush, rc.left, rc.right, rc.top + (4.0 + n as f32 * ROW_H) * s, o, g, c, nombre, sub, on);
        }
        rc.bottom + CC_GAP * s
    }

    /// Fila con su nombre a la izquierda y un selector de `ancho` a la derecha.
    fn fila_seg(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rc: D2D_RECT_F, top: f32, nombre: &str, seg: Seg, opciones: &[&str], ancho: f32, on: bool) {
        let s = self.scale_dpi;
        let cy = top + FILA_H / 2.0 * s;
        let r = D2D_RECT_F { left: rc.right - (14.0 + ancho) * s, top: cy - SEG_H / 2.0 * s, right: rc.right - 14.0 * s, bottom: cy + SEG_H / 2.0 * s };
        let tr = D2D_RECT_F { left: rc.left + 14.0 * s, right: r.left - 6.0 * s, ..r };
        self.label(rt, brush, nombre, tr, 12.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING, ink(if on { 1.0 } else { 0.4 }));
        let sel = self.seg_index(seg);
        self.segmented(rt, brush, r, seg, opciones, sel, on);
    }

    /// Explicación al pie de una tarjeta.
    fn nota(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rc: D2D_RECT_F, top: f32, t: &str) {
        let s = self.scale_dpi;
        self.small(rt, brush, t, D2D_RECT_F { left: rc.left + 14.0 * s, top, right: rc.right - 14.0 * s, bottom: top + 18.0 * s }, ink(0.58));
    }

    fn pag_apariencia(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let s = self.scale_dpi;
        let rc = self.card(rt, brush, x, y, w, FILA_H * 3.0 + 8.0, "", None);
        let fila = |n: f32| rc.top + (4.0 + n * FILA_H) * s;
        self.fila_seg(rt, brush, rc, fila(0.0), "Tema", Seg::Tema, &["Oscuro", "Claro", "Automático"], 264.0, true);
        self.colores(rt, brush, rc, fila(1.0));
        self.fila_seg(rt, brush, rc, fila(2.0), "Idioma", Seg::Idioma, &["Auto", "Español", "English"], 264.0, true);
        self.filas(rt, brush, x, rc.bottom + CC_GAP * s, w, &[(Opt::Animaciones, '\u{E916}', 0xFF375F, "Animaciones suaves", "Sin ellas todo cambia al instante y gasta algo menos", true)]);
    }

    /// Colores de acento: el elegido lleva un anillo.
    fn colores(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rc: D2D_RECT_F, top: f32) {
        let s = self.scale_dpi;
        let (cy, r, paso) = (top + FILA_H / 2.0 * s, 9.0 * s, 33.0 * s);
        let izq = rc.right - 14.0 * s - paso * gfx::ACENTOS.len() as f32;
        self.label(rt, brush, "Color", D2D_RECT_F { left: rc.left + 14.0 * s, top: cy - 10.0 * s, right: izq, bottom: cy + 10.0 * s }, 12.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING, ink(1.0));
        for (n, rgb) in gfx::ACENTOS.into_iter().enumerate() {
            let c = Vector2 { X: izq + (n as f32 + 0.5) * paso, Y: cy };
            let h = Hit::Acento(n);
            self.hits.push((D2D_RECT_F { left: c.X - paso / 2.0, top: cy - 14.0 * s, right: c.X + paso / 2.0, bottom: cy + 14.0 * s }, h));
            let elegido = self.cfg.acento == n;
            unsafe {
                brush.SetColor(&hex(rgb, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r }, brush);
                if elegido || self.panel_hover == Some(h) {
                    brush.SetColor(&ink(if elegido { 0.9 } else { 0.35 }));
                    rt.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: r + 3.5 * s, radiusY: r + 3.5 * s }, brush, 1.6 * s, None);
                }
            }
        }
    }

    fn pag_dock(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let s = self.scale_dpi;
        let y = self.filas(
            rt,
            brush,
            x,
            y,
            w,
            &[
                (Opt::Sistema, '\u{E9D9}', 0x0A84FF, "CPU y RAM", "Anillos de uso en el dock", true),
                (Opt::Escritorios, '\u{E7C4}', 0x64D2FF, "Escritorios virtuales", "Un botón, si tienes dos o más", true),
            ],
        );
        let y = self.filas(
            rt,
            brush,
            x,
            y,
            w,
            &[
                (Opt::Lupa, '\u{E71E}', 0x30B0C7, "Lupa del dock", "Los iconos crecen bajo el ratón", true),
                (Opt::Rueda, '\u{E767}', 0xFF453A, "Rueda sobre el dock", "Sube y baja el volumen", true),
                (Opt::Cascada, '\u{E8B7}', 0x34C759, "Carpetas en cascada", "Al arrastrar un archivo sobre una", true),
            ],
        );
        let rc = self.card(rt, brush, x, y, w, FILA_H + 8.0 + NOTA_H, "", None);
        self.fila_pantallas(rt, brush, rc, rc.top + 4.0 * s, Seg::DockPant, true);
        let nota = if self.n_monitores > 1 { "Si el dock se esconde en una, se esconde en todas" } else { "Conecta otra pantalla para elegir dónde sale" };
        self.nota(rt, brush, rc, rc.top + (4.0 + FILA_H) * s, nota);
    }

    /// En qué pantalla sale el dock o la isla: todas, la principal o una en concreto.
    fn fila_pantallas(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rc: D2D_RECT_F, top: f32, seg: Seg, on: bool) {
        let n = self.n_monitores;
        let mut nombres: Vec<String> = vec!["Todas".into(), "Principal".into()];
        nombres.extend((2..=n).map(|i| format!("Pantalla {i}")));
        let opciones: Vec<&str> = nombres.iter().map(String::as_str).collect();
        self.fila_seg(rt, brush, rc, top, "Pantallas", seg, &opciones, if n > 2 { 312.0 } else { 264.0 }, on && n > 1);
    }

    fn pag_inicio(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let ocupada = "Lo está usando otro programa";
        let atajo = if self.atajo_ocupado { ocupada } else { "También abre este menú" };
        let win = if self.win_ocupada { ocupada } else { "Abre este menú; con 1 a 9, una app" };
        let (boton, propio) = (self.cfg.inicio, self.cfg.inicio_propio);
        self.filas(
            rt,
            brush,
            x,
            y,
            w,
            &[
                (Opt::Inicio, '\u{E80F}', 0x0078D4, "Botón de inicio", "A la izquierda del dock", true),
                (Opt::InicioPropio, '\u{E71D}', 0x30B0C7, "Menú de inicio propio", "Apagado, abre el de Windows", boton),
                (Opt::TeclaWin, '\u{F0E2}', 0x5856D6, "Tecla Windows", win, boton && propio),
                (Opt::Atajo, '\u{E765}', 0x5E5CE6, "Atajo Alt + Espacio", atajo, propio),
            ],
        );
    }

    fn pag_isla(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let s = self.scale_dpi;
        let y = self.filas(rt, brush, x, y, w, &[(Opt::Isla, '\u{E7F4}', 0xBF5AF2, "Dynamic Island", "Música, Claude y avisos arriba", true)]);
        let on = self.cfg.isla;
        let rc = self.card(rt, brush, x, y, w, H_ISLA, "", None);
        self.fila_seg(rt, brush, rc, rc.top + 4.0 * s, "Forma", Seg::IslaForma, &["Integrada", "Flotante"], 264.0, on);
        self.fila_pantallas(rt, brush, rc, rc.top + (4.0 + FILA_H) * s, Seg::IslaPant, on);
        let my = rc.top + (8.0 + FILA_H * 2.0) * s;
        self.label(rt, brush, "Con una ventana maximizada", D2D_RECT_F { left: rc.left + 14.0 * s, top: my, right: rc.right - 14.0 * s, bottom: my + 18.0 * s }, 12.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING, ink(if on { 1.0 } else { 0.4 }));
        let segr = D2D_RECT_F { left: rc.left + 14.0 * s, top: my + 22.0 * s, right: rc.right - 14.0 * s, bottom: my + (22.0 + SEG_H) * s };
        let sel = self.seg_index(Seg::IslaMax);
        self.segmented(rt, brush, segr, Seg::IslaMax, &["Esconderse", "Rayita", "Siempre visible"], sel, on);
        let nota = match self.cfg.isla_max {
            _ if !on => "Activa la Dynamic Island para elegir",
            IslaMax::Esconder => "Sube y se esconde; acerca el ratón al borde para verla",
            IslaMax::Rayita => "Queda una rayita fina que se abre al pasar el ratón",
            IslaMax::Visible => "Se queda como siempre, aunque tape algo la ventana",
        };
        self.nota(rt, brush, rc, segr.bottom + 6.0 * s, nota);
    }

    fn pag_widgets(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        use super::widgets::{TAMANOS, TIPOS};
        let s = self.scale_dpi;
        let on = self.cfg.widgets;
        let y = self.filas(rt, brush, x, y, w, &[(Opt::Widgets, '\u{E80A}', 0xFF375F, "Widgets del escritorio", "Sobre el fondo, debajo de tus ventanas", true)]);
        // Uno por fila: si sale y de qué tamaño.
        let rc = self.card(rt, brush, x, y, w, h_filas(TIPOS.len()), "", None);
        let detalles = [('\u{E121}', 0x5E5CE6, "Fecha y hora"), ('\u{E9D9}', 0x0A84FF, "Uso del PC"), ('\u{E8BD}', 0xD97757, "Límites")];
        for (i, (t, (g, c, sub))) in TIPOS.iter().zip(detalles).enumerate() {
            let top = rc.top + (4.0 + i as f32 * ROW_H) * s;
            let o = Opt::Widget(i as u8);
            self.switch_row_r(rt, brush, rc.left, rc.right, top, o, g, c, t.2, sub, on, 200.0);
            let cy = top + ROW_H / 2.0 * s;
            let r = D2D_RECT_F { left: rc.right - 266.0 * s, top: cy - 14.0 * s, right: rc.right - 78.0 * s, bottom: cy + 14.0 * s };
            let seg = Seg::Tamano(i as u8);
            let sel = self.seg_index(seg);
            self.segmented(rt, brush, r, seg, &TAMANOS.map(|t| t.0), sel, on && self.opt_value(o));
        }
        let rc = self.card(rt, brush, x, rc.bottom + CC_GAP * s, w, FILA_H + 8.0 + NOTA_H, "", None);
        self.fila_seg(rt, brush, rc, rc.top + 4.0 * s, "Cristal", Seg::Cristal, &["Transparente", "Esmerilado", "Oscuro"], 288.0, on);
        let nota = match self.cfg.cristal {
            0 => "Se ve tu fondo; las letras, en blanco o en negro según lo claro que sea",
            1 if !crate::config::transparencia() => "Enciende los efectos de transparencia de Windows para desenfocar",
            1 => "Tu fondo desenfocado; las letras, según lo claro que sea",
            _ => "Como los paneles; con el tema claro, blanco",
        };
        self.nota(rt, brush, rc, rc.top + (4.0 + FILA_H) * s, nota);
        let rc = self.card(rt, brush, x, rc.bottom + CC_GAP * s, w, 56.0, "", None);
        self.nota(rt, brush, D2D_RECT_F { right: rc.right - 160.0 * s, ..rc }, rc.top + 10.0 * s, "Arrástralos para moverlos y tira");
        self.nota(rt, brush, D2D_RECT_F { right: rc.right - 160.0 * s, ..rc }, rc.top + 27.0 * s, "de su esquina para el tamaño");
        let br = D2D_RECT_F { left: rc.right - 166.0 * s, top: rc.top + 12.0 * s, right: rc.right - 14.0 * s, bottom: rc.top + 44.0 * s };
        if on {
            self.button(rt, brush, br, "Ponerlos en columna", Hit::OrdenarWidgets, 0);
        }
    }

    fn pag_cuentas(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let y = self.filas(
            rt,
            brush,
            x,
            y,
            w,
            &[
                (Opt::Claude, '\u{E8BD}', 0xD97757, "Claude", "Uso, límites y sesiones", true),
                (Opt::Productividad, '\u{E821}', 0xFF9F0A, "Apartado de Productividad", "Claude y su uso juntos, entre rayas", self.cfg.claude),
            ],
        );
        self.draw_account(rt, brush, x, y, w);
    }

    fn pag_consumo(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let s = self.scale_dpi;
        let (fg, muted) = (ink(1.0), ink(0.58));
        let rc = self.card(rt, brush, x, y, w, FILA_H + 8.0, "", None);
        self.fila_seg(rt, brush, rc, rc.top + 4.0 * s, "Leer CPU y RAM cada", Seg::Refresco, &["2 s", "5 s", "10 s"], 200.0, self.cfg.sistema);
        // Medidor
        let rc = self.card(rt, brush, x, rc.bottom + CC_GAP * s, w, H_MEDIDOR, "", None);
        let lec = self.lectura;
        let tiles = [
            (format!("{} MB", dec(lec.mem_mb, 0)), "Memoria"),
            (format!("{} %", dec(lec.cpu, 1)), "CPU"),
            (lec.gpu.map(|g| format!("{} %", dec(g, 1))).unwrap_or_else(|| "…".into()), "GPU"),
        ];
        let tw = (w - (28.0 + 16.0) * s) / 3.0;
        for (n, (val, name)) in tiles.iter().enumerate() {
            let tl = rc.left + 14.0 * s + n as f32 * (tw + 8.0 * s);
            let tr = D2D_RECT_F { left: tl, top: rc.top + 14.0 * s, right: tl + tw, bottom: rc.top + 74.0 * s };
            unsafe {
                brush.SetColor(&ink(0.06));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: tr, radiusX: 10.0 * s, radiusY: 10.0 * s }, brush);
            }
            self.label(rt, brush, val, D2D_RECT_F { top: tr.top + 9.0 * s, bottom: tr.top + 33.0 * s, ..tr }, 17.0, 700, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
            self.label(rt, brush, name, D2D_RECT_F { top: tr.top + 33.0 * s, bottom: tr.top + 51.0 * s, ..tr }, 11.0, 500, DWRITE_TEXT_ALIGNMENT_CENTER, muted);
        }
        let pie = format!("Media desde que arrancó: {} % de CPU · {}", dec(lec.cpu_media, 2), duracion(lec.uptime));
        self.nota(rt, brush, rc, rc.top + 82.0 * s, &pie);
    }

    /// Líneas de notas que enseña la tarjeta de versión nueva (0 = no hay tarjeta).
    pub fn lineas_novedades(&self) -> usize {
        use crate::actualizar::Estado;
        match &self.act {
            Estado::AlDia => 0,
            Estado::Disponible(n) => n.notas.lines().count().clamp(1, NOTAS_MAX),
            Estado::Descargando(_) | Estado::Error(_) => 1,
        }
    }

    /// Hay versión nueva: tarjeta con sus novedades y el botón para actualizar. Devuelve la `y`
    /// por la que siguen las demás tarjetas.
    fn draw_novedades(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) -> f32 {
        use crate::actualizar::Estado;
        let n = self.lineas_novedades();
        if n == 0 {
            return y;
        }
        let s = self.scale_dpi;
        let h = h_novedades(n) - CC_GAP;
        let (titulo, lineas, boton): (String, Vec<String>, Option<&str>) = match self.act.clone() {
            Estado::Disponible(v) => {
                let l: Vec<String> = v.notas.lines().take(NOTAS_MAX).map(String::from).collect();
                (format!("Nueva versión {}", v.version), if l.is_empty() { vec!["Mejoras y arreglos".into()] } else { l }, Some("Actualizar"))
            }
            Estado::Descargando(v) => (format!("Nueva versión {v}"), vec!["Descargando… el instalador se abrirá solo".into()], None),
            Estado::Error(e) => ("No se pudo actualizar".into(), vec![e], Some("Reintentar")),
            Estado::AlDia => return y,
        };
        let rc = self.card(rt, brush, x, y, w / s, h, &titulo, None);
        for (i, t) in lineas.iter().enumerate() {
            let top = rc.top + (TITLE_H + i as f32 * 18.0) * s;
            self.small(rt, brush, &format!("·  {t}"), D2D_RECT_F { left: rc.left + 14.0 * s, top, right: rc.right - 150.0 * s, bottom: top + 18.0 * s }, ink(0.75));
        }
        if let Some(b) = boton {
            let cy = (rc.top + rc.bottom) / 2.0;
            let br = D2D_RECT_F { left: rc.right - 134.0 * s, top: cy - 16.0 * s, right: rc.right - 14.0 * s, bottom: cy + 16.0 * s };
            self.button(rt, brush, br, b, Hit::Actualizar, 1);
        }
        y + h_novedades(n) * s
    }

    /// Llega el resultado de comprobar o descargar una versión: aviso en la isla la primera vez.
    pub fn actualizacion(&mut self) {
        use crate::actualizar::Estado;
        let antes = !matches!(self.act, Estado::AlDia);
        self.act = self.act_shared.lock().map(|g| g.clone()).unwrap_or_default();
        if antes != !matches!(self.act, Estado::AlDia) {
            self.rebuild_items(); // aparece o se va el botón de actualizar del dock
        }
        self.invalidate_todas();
        // Con un juego a pantalla completa no se interrumpe: el aviso espera a que salgas.
        if let Estado::Disponible(n) = &self.act.clone() && !self.modo_juego {
            if self.act_avisada != n.version {
                self.act_avisada = n.version.clone();
                let (v, nota) = (n.version.clone(), n.notas.lines().next().unwrap_or("Toca para ver las novedades").to_string());
                // Los avisos salen en la isla de la pantalla principal.
                let base = self.cur;
                self.en_todas(|d| d.island_aviso_version(&v, &nota));
                self.usar(base);
            }
        }
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Settings) {
            self.resize_panel();
            self.draw_panel();
        }
    }

    /// Tarjeta con título; devuelve su rectángulo. `chip`: texto y color a la derecha del título.
    #[allow(clippy::too_many_arguments)]
    fn card(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, h: f32, title: &str, chip: Option<(&str, u32)>) -> D2D_RECT_F {
        let s = self.scale_dpi;
        let rc = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h * s };
        unsafe {
            brush.SetColor(&ink(0.08));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rc, radiusX: CARD_R * s, radiusY: CARD_R * s }, brush);
        }
        let tr = D2D_RECT_F { left: rc.left + 14.0 * s, top: rc.top + 8.0 * s, right: rc.right - 14.0 * s, bottom: rc.top + 26.0 * s };
        self.label(rt, brush, title, tr, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, ink(1.0));
        if let Some((t, c)) = chip {
            let col = hex(c, 1.0);
            self.label(rt, brush, t, tr, 11.0, 600, DWRITE_TEXT_ALIGNMENT_TRAILING, col);
            if let Some(f) = self.text.format(11.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                let (w, _) = self.text.measure(&f, t, 400.0 * s);
                unsafe {
                    brush.SetColor(&col);
                    let c = Vector2 { X: tr.right - w - 7.0 * s, Y: (tr.top + tr.bottom) / 2.0 };
                    rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: 3.0 * s, radiusY: 3.0 * s }, brush);
                }
            }
        }
        rc
    }

    fn small(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, t: &str, r: D2D_RECT_F, c: D2D1_COLOR_F) {
        let s = self.scale_dpi;
        unsafe { brush.SetColor(&c) };
        if let Some(f) = self.text.line(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
            self.text.draw(rt, &f, t, r, brush);
        }
    }

    /// Icono blanco sobre un círculo de color (como los ajustes de iOS).
    fn icon_badge(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, c: Vector2, g: char, rgb: u32) {
        self.insignia(rt, brush, c, g, rgb, 14.0);
    }

    fn insignia(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, c: Vector2, g: char, rgb: u32, radio: f32) {
        let s = self.scale_dpi;
        let rad = radio * s;
        unsafe {
            brush.SetColor(&hex(rgb, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: rad, radiusY: rad }, brush);
            brush.SetColor(&color(1.0, 1.0, 1.0, 1.0));
        }
        self.glyph(rt, brush, g, D2D_RECT_F { left: c.X - rad, top: c.Y - rad, right: c.X + rad, bottom: c.Y + rad }, radio * 0.93 * s);
    }

    /// Fila con icono, nombre, explicación e interruptor. Toda la fila es pulsable.
    #[allow(clippy::too_many_arguments)]
    fn switch_row(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, left: f32, right: f32, top: f32, o: Opt, g: char, rgb: u32, name: &str, sub: &str, enabled: bool) {
        self.switch_row_r(rt, brush, left, right, top, o, g, rgb, name, sub, enabled, 0.0);
    }

    /// Como `switch_row`, dejando `reserve` lógicos libres a la izquierda del interruptor.
    #[allow(clippy::too_many_arguments)]
    fn switch_row_r(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, left: f32, right: f32, top: f32, o: Opt, g: char, rgb: u32, name: &str, sub: &str, enabled: bool, reserve: f32) {
        let s = self.scale_dpi;
        let row = D2D_RECT_F { left: left + 4.0 * s, top, right: right - 4.0 * s, bottom: top + ROW_H * s };
        if enabled {
            self.hits.push((row, Hit::Opt(o)));
            if self.panel_hover == Some(Hit::Opt(o)) {
                unsafe {
                    brush.SetColor(&ink(0.05));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 10.0 * s, radiusY: 10.0 * s }, brush);
                }
            }
        }
        let c = Vector2 { X: left + 28.0 * s, Y: top + ROW_H / 2.0 * s };
        self.icon_badge(rt, brush, c, g, rgb);
        let tx = left + 52.0 * s;
        let tr = right - (68.0 + reserve) * s;
        self.label(rt, brush, name, D2D_RECT_F { left: tx, top: c.Y - 17.0 * s, right: tr, bottom: c.Y + 1.0 * s }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, ink(1.0));
        self.small(rt, brush, sub, D2D_RECT_F { left: tx, top: c.Y, right: tr, bottom: c.Y + 16.0 * s }, ink(0.58));
        // Interruptor de cristal líquido (52×28, pomo en píldora de 32×22): el pomo viaja con un
        // muelle y, mientras viaja, se vuelve una lente de vidrio algo mayor que deja ver la pista.
        let (p, l) = self.sw.get(&o).map(|(p, l)| (*p, *l)).unwrap_or_else(|| {
            let v = if self.opt_value(o) { 1.0 } else { 0.0 };
            (gfx::Muelle::apple(v, 0.4, 0.15, 0.002), gfx::Muelle::apple(0.0, 0.35, 0.15, 0.002))
        });
        let v = p.v.clamp(0.0, 1.0);
        let lens = l.v.clamp(0.0, 1.0);
        let track = D2D_RECT_F { left: right - 66.0 * s, top: c.Y - 14.0 * s, right: right - 14.0 * s, bottom: c.Y + 14.0 * s };
        let off = ink(0.16);
        let on = gfx::encendido();
        let mix = |a: f32, b: f32| a + (b - a) * v;
        let (pad, kw, kh) = (3.0 * s, 32.0 * s, 22.0 * s);
        let travel = (track.right - track.left) - pad * 2.0 - kw;
        let cx = track.left + pad + v * travel + kw / 2.0;
        // Estirado en la dirección del viaje, como una gota.
        let stretch = 1.0 + (p.vel.abs() * travel / (900.0 * s)).min(0.35);
        let w = kw * (1.0 + 0.6 * lens) * stretch;
        let h = kh * (1.0 + 0.55 * lens) / stretch.sqrt();
        let knob = D2D_RECT_F { left: cx - w / 2.0, top: c.Y - h / 2.0, right: cx + w / 2.0, bottom: c.Y + h / 2.0 };
        unsafe {
            brush.SetColor(&D2D1_COLOR_F { r: mix(off.r, on.r), g: mix(off.g, on.g), b: mix(off.b, on.b), a: mix(off.a, on.a) });
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 14.0 * s, radiusY: 14.0 * s }, brush);
            // Pomo blanco sólido que se funde en cristal mientras es lente.
            let solid = 1.0 - lens;
            if solid > 0.01 {
                let mut sh = knob;
                sh.top += 1.0 * s;
                sh.bottom += 1.0 * s;
                brush.SetColor(&color(0.0, 0.0, 0.0, 0.18 * solid));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: sh, radiusX: h / 2.0, radiusY: h / 2.0 }, brush);
                brush.SetColor(&color(1.0, 1.0, 1.0, solid));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: knob, radiusX: h / 2.0, radiusY: h / 2.0 }, brush);
            }
        }
        gfx::glass_bubble(rt, knob, s, lens);
    }

    /// Selector de varias opciones; `enabled = false` lo atenúa y no responde.
    #[allow(clippy::too_many_arguments)]
    fn segmented(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, seg: Seg, labels: &[&str], sel: usize, enabled: bool) {
        let s = self.scale_dpi;
        let k = if enabled { 1.0 } else { 0.4 };
        let rad = (r.bottom - r.top) / 2.0;
        unsafe {
            brush.SetColor(&ink(0.08));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: rad, radiusY: rad }, brush);
        }
        let n = labels.len() as f32;
        let pad = 3.0 * s;
        let w = (r.right - r.left - pad * 2.0) / n;
        let cell = |i: f32| D2D_RECT_F { left: r.left + pad + i * w, top: r.top + pad, right: r.left + pad + (i + 1.0) * w, bottom: r.bottom - pad };
        // Hover y zonas pulsables
        for i in 0..labels.len() {
            let h = Hit::Seg(seg, i);
            let c = cell(i as f32);
            if enabled {
                self.hits.push((c, h));
                if i != sel && self.panel_hover == Some(h) {
                    unsafe {
                        brush.SetColor(&ink(0.06));
                        let cr = (c.bottom - c.top) / 2.0;
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: c, radiusX: cr, radiusY: cr }, brush);
                    }
                }
            }
        }
        // Burbuja de cristal que viaja a la opción elegida y se estira mientras viaja.
        let x = self.segs.get(&seg).copied().unwrap_or(gfx::Muelle::apple(sel as f32, 0.5, 0.2, 0.002));
        let b = cell(x.v);
        let stretch = 1.0 + (x.vel.abs() * w / (1600.0 * s)).min(0.45);
        let (cx, cy) = ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
        let (bw, bh) = ((b.right - b.left) * stretch, (b.bottom - b.top) / stretch.sqrt());
        let bubble = D2D_RECT_F { left: cx - bw / 2.0, top: cy - bh / 2.0, right: cx + bw / 2.0, bottom: cy + bh / 2.0 };
        gfx::glass_bubble(rt, bubble, s, k);
        // Textos: el elegido resalta según lo cerca que está la burbuja.
        for (i, t) in labels.iter().enumerate() {
            let near = (1.0 - (x.v - i as f32).abs()).clamp(0.0, 1.0);
            let c = ink((0.62 + 0.38 * near) * k);
            self.label(rt, brush, t, cell(i as f32), 12.0, if near > 0.5 { 700 } else { 500 }, DWRITE_TEXT_ALIGNMENT_CENTER, c);
        }
    }

    /// Botón en forma de píldora. `kind`: 0 normal, 1 principal (color de acento), 2 peligro.
    fn button(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, t: &str, h: Hit, kind: u8) {
        let s = self.scale_dpi;
        self.hits.push((r, h));
        let hover = self.panel_hover == Some(h);
        let red = if gfx::is_light() { 0xD93A3A } else { 0xFF6B6B };
        let (fill, txt) = match kind {
            1 => (gfx::acento(if hover { 1.0 } else { 0.9 }), gfx::sobre_acento(1.0)),
            3 => (hex(0xE5484D, if hover { 1.0 } else { 0.9 }), color(1.0, 1.0, 1.0, 1.0)),
            2 => (ink(if hover { 0.16 } else { 0.10 }), hex(red, 1.0)),
            _ => (ink(if hover { 0.16 } else { 0.10 }), ink(1.0)),
        };
        unsafe {
            brush.SetColor(&fill);
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 10.0 * s, radiusY: 10.0 * s }, brush);
        }
        self.label(rt, brush, t, r, 12.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, txt);
    }

    fn draw_account(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32) {
        let s = self.scale_dpi;
        let n = self.cuentas.len();
        let chip = if !self.cfg.claude { ("Claude desactivado", 0xAEAEB2) } else { ("Un widget por cuenta", if gfx::is_light() { 0x6E6E73 } else { 0xAEAEB2 }) };
        let rc = self.card(rt, brush, x, y, w, h_cuentas(n), "Cuentas", Some(chip));
        // Una fila por cuenta: su color (clic para cambiarlo), su nombre, iniciar sesión,
        // cambiar el nombre y si su uso sale en el dock.
        let row0 = rc.top + TITLE_H * s;
        let usos = self.usos.clone();
        for (i, c) in self.cuentas.clone().iter().enumerate() {
            let top = row0 + i as f32 * ROW_H * s;
            let g = if c.prov == crate::cuentas::Prov::Codex { '\u{E943}' } else { '\u{E8BD}' };
            let sub = usos
                .iter()
                .find(|(id, _)| *id == c.id)
                .and_then(|(_, u)| u.aviso.clone())
                .unwrap_or_else(|| if c.principal { format!("{} · principal", c.detalle) } else { c.detalle.clone() });
            self.switch_row_r(rt, brush, rc.left, rc.right, top, Opt::Cuenta(i as u8), g, c.color, &c.nombre, &sub, self.cfg.claude, 56.0);
            let cy = top + ROW_H / 2.0 * s;
            self.hits.push((D2D_RECT_F { left: rc.left + 13.0 * s, top: cy - 15.0 * s, right: rc.left + 43.0 * s, bottom: cy + 15.0 * s }, Hit::AcctColor(i)));
            // Botones pequeños: iniciar sesión y cambiar el nombre.
            for (k, (h, glyph)) in [(Hit::AcctLogin(i), '\u{E8D7}'), (Hit::AcctRename(i), '\u{E70F}')].into_iter().enumerate() {
                let cx = rc.right - (108.0 - k as f32 * 28.0) * s;
                let r = D2D_RECT_F { left: cx - 12.0 * s, top: cy - 12.0 * s, right: cx + 12.0 * s, bottom: cy + 12.0 * s };
                self.hits.push((r, h));
                unsafe {
                    brush.SetColor(&ink(if self.panel_hover == Some(h) { 0.18 } else { 0.08 }));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 12.0 * s, radiusY: 12.0 * s }, brush);
                    brush.SetColor(&ink(0.85));
                }
                self.glyph(rt, brush, glyph, r, 11.0 * s);
            }
        }
        if n == 0 {
            let r = D2D_RECT_F { left: rc.left, top: row0, right: rc.right, bottom: row0 + ROW_H * s };
            self.nota(rt, brush, r, row0 + 11.0 * s, "Aún no hay ninguna en este PC: añade la tuya");
        }
        // Añadir cuentas
        let by = row0 + n.max(1) as f32 * ROW_H * s + 8.0 * s;
        let bl = rc.left + 14.0 * s;
        let br = rc.right - 14.0 * s;
        let half = (br - bl - 8.0 * s) / 2.0;
        self.button(rt, brush, D2D_RECT_F { left: bl, top: by, right: bl + half, bottom: by + 32.0 * s }, "+ Cuenta de Claude", Hit::AddClaude, 0);
        self.button(rt, brush, D2D_RECT_F { left: br - half, top: by, right: br, bottom: by + 32.0 * s }, "+ Cuenta de Codex", Hit::AddCodex, 0);
    }
}
