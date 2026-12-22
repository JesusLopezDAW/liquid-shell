//! Calendario del reloj: el mes en una cuadrícula, los festivos nacionales de España y lo que falta
//! para el día elegido. Con la rueda o las flechas se cambia de mes. Las notificaciones siguen siendo
//! las de Windows (botón de abajo).

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_N};
use windows::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_MOUSEWHEEL};
use windows::core::Interface;
use windows_numerics::Vector2;

use super::{Dock, Hit, PANEL_PAD, PANEL_RADIUS, PanelKind};
use crate::gfx::{self, color, hex, ink};
use crate::sysinfo::{DIAS, MESES};

const CELDA: (f32, f32) = (40.0, 36.0);
const CAB_H: f32 = 32.0;
const SEMANA_H: f32 = 24.0;
const PIE_H: f32 = 40.0;
const BOTON_H: f32 = 32.0;
pub const CAL_W: f32 = PANEL_PAD * 2.0 + CELDA.0 * 7.0;
pub const CAL_H: f32 = PANEL_PAD * 2.0 + CAB_H + SEMANA_H + CELDA.1 * 6.0 + 8.0 + PIE_H + 8.0 + BOTON_H;

/// Zonas pulsables.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zona {
    Antes,
    Hoy,
    Despues,
    /// Día, contado desde el 1 de enero de 1970.
    Dia(i32),
    Avisos,
}

#[derive(Default)]
pub struct Calendario {
    hoy: i32,
    elegido: i32,
    /// Mes a la vista.
    anyo: i32,
    mes: u32,
    /// Giro de la rueda que aún no llega a un paso (paneles táctiles).
    giro: f32,
}

/// Días desde el 1 de enero de 1970 (calendario gregoriano).
fn dia_de(a: i32, m: u32, d: u32) -> i32 {
    let a = if m <= 2 { a - 1 } else { a };
    let era = a.div_euclid(400);
    let ano = a.rem_euclid(400);
    let mes = (m as i32 + 9) % 12;
    let dia = (153 * mes + 2) / 5 + d as i32 - 1;
    era * 146_097 + ano * 365 + ano / 4 - ano / 100 + dia - 719_468
}

/// Lo contrario: año, mes y día.
fn fecha(n: i32) -> (i32, u32, u32) {
    let z = n + 719_468;
    let era = z.div_euclid(146_097);
    let d = z.rem_euclid(146_097);
    let a = (d - d / 1460 + d / 36_524 - d / 146_096) / 365;
    let resto = d - (365 * a + a / 4 - a / 100);
    let m = (5 * resto + 2) / 153;
    let mes = if m < 10 { m + 3 } else { m - 9 } as u32;
    (a + era * 400 + i32::from(mes <= 2), mes, (resto - (153 * m + 2) / 5 + 1) as u32)
}

/// Día de la semana, de lunes (0) a domingo (6).
fn dia_semana(n: i32) -> i32 {
    (n + 3).rem_euclid(7)
}

/// Número de semana como se cuenta en Europa: la que tiene el jueves dentro del año.
fn semana(n: i32) -> i32 {
    let jueves = n - dia_semana(n) + 3;
    (jueves - dia_de(fecha(jueves).0, 1, 1)) / 7 + 1
}

/// Domingo de Pascua (algoritmo de Butcher).
fn pascua(a: i32) -> i32 {
    let (g, siglo, resto) = (a % 19, a / 100, a % 100);
    let h = (19 * g + siglo - siglo / 4 - (siglo - (siglo + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (siglo % 4) + 2 * (resto / 4) - h - resto % 4) % 7;
    let m = (g + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    dia_de(a, (n / 31) as u32, (n % 31 + 1) as u32)
}

/// Festivos de toda España. Los de cada comunidad y los que se pasan al lunes cambian cada año.
fn festivo(n: i32) -> Option<&'static str> {
    let (a, m, d) = fecha(n);
    Some(match (m, d) {
        (1, 1) => "Año Nuevo",
        (1, 6) => "Reyes",
        (5, 1) => "Día del Trabajo",
        (8, 15) => "La Asunción",
        (10, 12) => "Fiesta Nacional",
        (11, 1) => "Todos los Santos",
        (12, 6) => "Día de la Constitución",
        (12, 8) => "La Inmaculada",
        (12, 25) => "Navidad",
        _ if n == pascua(a) - 2 => "Viernes Santo",
        _ => return None,
    })
}

/// «Hoy», «Mañana», «Dentro de 9 días», «Hace 2 días».
fn distancia(dias: i32) -> String {
    match dias {
        0 => "Hoy".into(),
        1 => "Mañana".into(),
        -1 => "Ayer".into(),
        n if n > 0 => format!("Dentro de {n} días"),
        n => format!("Hace {} días", -n),
    }
}

/// Para el widget del reloj: el festivo que se acerca o, si no hay, el número de semana.
pub(super) fn pie_de_hoy() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let hoy = dia_de(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
    match (0..=15).find_map(|d| festivo(hoy + d).map(|f| (d, f))) {
        Some((0, f)) => f.to_string(),
        Some((1, f)) => format!("{f}, mañana"),
        Some((d, f)) => format!("{f}, en {d} días"),
        None => format!("Semana {}", semana(hoy)),
    }
}

impl Calendario {
    fn a_hoy(&mut self) {
        let t = unsafe { GetLocalTime() };
        self.hoy = dia_de(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
        self.elegido = self.hoy;
        (self.anyo, self.mes) = (t.wYear as i32, t.wMonth as u32);
        self.giro = 0.0;
    }

    fn mover(&mut self, meses: i32) {
        let n = self.anyo * 12 + self.mes as i32 - 1 + meses;
        // Los años que Windows sabe manejar.
        let n = n.clamp(1601 * 12, 9999 * 12 + 11);
        (self.anyo, self.mes) = (n.div_euclid(12), n.rem_euclid(12) as u32 + 1);
    }
}

impl Dock {
    pub(super) fn abrir_calendario(&mut self, i: usize) {
        if !(self.panel.visible() && self.panel_kind == Some(PanelKind::Calendario)) {
            self.cal.a_hoy();
        }
        self.open_panel(PanelKind::Calendario, i);
    }

    pub(super) fn calendario_pulsar(&mut self, z: Zona) {
        match z {
            Zona::Antes => self.cal.mover(-1),
            Zona::Despues => self.cal.mover(1),
            Zona::Hoy => self.cal.a_hoy(),
            Zona::Dia(n) => {
                self.cal.elegido = n;
                (self.cal.anyo, self.cal.mes, _) = fecha(n);
            }
            Zona::Avisos => {
                self.panel.hide();
                return crate::apps::hotkey(&[VK_LWIN, VK_N]);
            }
        }
        self.draw_panel();
    }

    /// Rueda y flechas. Devuelve `false` si el panel abierto no es el calendario.
    pub(super) fn calendario_tecla(&mut self, msg: u32, v: usize) -> bool {
        if !self.panel.visible() || self.panel_kind != Some(PanelKind::Calendario) {
            return false;
        }
        let c = &mut self.cal;
        let meses = match (msg, v & 0xFF) {
            (WM_MOUSEWHEEL, _) => {
                c.giro -= v as isize as f32 / 120.0;
                let pasos = c.giro.trunc();
                c.giro -= pasos;
                pasos as i32
            }
            (WM_KEYDOWN, 0x25 | 0x26 | 0x21) => -1, // izquierda, arriba, Re Pág
            (WM_KEYDOWN, 0x27 | 0x28 | 0x22) => 1,
            (WM_KEYDOWN, 0x24) => {
                c.a_hoy(); // Inicio
                0
            }
            _ => return true,
        };
        c.mover(meses);
        self.draw_panel();
        true
    }

    pub(super) fn draw_calendario(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let (fg, muted) = (ink(1.0), ink(0.58));
        let (l, r) = (PANEL_PAD * s, pw as f32 - PANEL_PAD * s);
        let (hoy, elegido, anyo, mes) = (self.cal.hoy, self.cal.elegido, self.cal.anyo, self.cal.mes);
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, pw as f32, ph as f32, PANEL_RADIUS * s, s);
            let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
            let resalte = |dock: &Self, z: Zona, rc: D2D_RECT_F, base: f32| {
                let a = base + if dock.panel_hover == Some(Hit::Cal(z)) { 0.08 } else { 0.0 };
                if a > 0.0 {
                    brush.SetColor(&ink(a));
                    let rad = (rc.bottom - rc.top) / 2.0;
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rc, radiusX: rad, radiusY: rad }, &brush);
                }
            };

            // Mes y flechas; «Hoy» solo si se está mirando otro día u otro mes.
            let top = PANEL_PAD * s;
            let caja = |x: f32, w: f32| D2D_RECT_F { left: x, top, right: x + w * s, bottom: top + 28.0 * s };
            let mut titulo = MESES[mes as usize - 1].to_string();
            titulo[..1].make_ascii_uppercase();
            let tr = D2D_RECT_F { left: l + 8.0 * s, ..caja(l, 160.0) };
            self.label(&rt, &brush, &format!("{titulo} {anyo}"), tr, 15.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            let (ra, rd) = (caja(r - 60.0 * s, 28.0), caja(r - 28.0 * s, 28.0));
            for (z, rc, g) in [(Zona::Antes, ra, '\u{E76B}'), (Zona::Despues, rd, '\u{E76C}')] {
                self.hits.push((rc, Hit::Cal(z)));
                resalte(self, z, rc, 0.08);
                brush.SetColor(&fg);
                self.glyph(&rt, &brush, g, rc, 10.0 * s);
            }
            let (ha, hm, _) = fecha(hoy);
            if (ha, hm) != (anyo, mes) || elegido != hoy {
                let rc = caja(r - 112.0 * s, 48.0);
                self.hits.push((rc, Hit::Cal(Zona::Hoy)));
                resalte(self, Zona::Hoy, rc, 0.08);
                self.label(&rt, &brush, "Hoy", rc, 12.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
            }

            // Días de la semana y seis filas fijas: el panel no cambia de alto de un mes a otro.
            let y = top + CAB_H * s;
            let iniciales = crate::idioma::INICIALES[usize::from(crate::idioma::ingles())];
            for i in 0..7 {
                let d = iniciales[(i + 1) % 7];
                let x = l + i as f32 * CELDA.0 * s;
                let rc = D2D_RECT_F { left: x, top: y, right: x + CELDA.0 * s, bottom: y + SEMANA_H * s };
                self.label(&rt, &brush, d, rc, 11.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, muted);
            }
            let y = y + SEMANA_H * s;
            let uno = dia_de(anyo, mes, 1);
            let primero = uno - dia_semana(uno);
            for k in 0..42 {
                let n = primero + k;
                let (_, m, d) = fecha(n);
                let c = Vector2 { X: l + ((k % 7) as f32 + 0.5) * CELDA.0 * s, Y: y + ((k / 7) as f32 + 0.5) * CELDA.1 * s };
                let rc = D2D_RECT_F { left: c.X - 16.0 * s, top: c.Y - 16.0 * s, right: c.X + 16.0 * s, bottom: c.Y + 16.0 * s };
                self.hits.push((rc, Hit::Cal(Zona::Dia(n))));
                resalte(self, Zona::Dia(n), rc, 0.0);
                let redondo = D2D1_ELLIPSE { point: c, radiusX: 15.0 * s, radiusY: 15.0 * s };
                if n == hoy {
                    brush.SetColor(&gfx::acento(1.0));
                    rt.FillEllipse(&redondo, &brush);
                } else if n == elegido {
                    brush.SetColor(&ink(0.16));
                    rt.FillEllipse(&redondo, &brush);
                }
                let fiesta = festivo(n).is_some();
                let rojo = if gfx::is_light() { 0xD70015 } else { 0xFF6961 };
                let mut tinta = if n == hoy {
                    gfx::sobre_acento(1.0)
                } else if fiesta {
                    hex(rojo, 1.0)
                } else {
                    ink(if k % 7 >= 5 { 0.65 } else { 1.0 })
                };
                if m != mes && n != hoy {
                    tinta.a *= 0.4;
                }
                self.label(&rt, &brush, &d.to_string(), rc, 13.0, if n == hoy || fiesta { 700 } else { 500 }, DWRITE_TEXT_ALIGNMENT_CENTER, tinta);
            }

            // El día elegido.
            let y = y + (CELDA.1 * 6.0 + 8.0) * s;
            let (_, m, d) = fecha(elegido);
            let mut linea = format!("{}, {d} de {}", DIAS[(dia_semana(elegido) as usize + 1) % 7], MESES[m as usize - 1]);
            linea[..1].make_ascii_uppercase();
            let fila = |dy: f32, h: f32| D2D_RECT_F { left: l + 8.0 * s, top: y + dy * s, right: r - 8.0 * s, bottom: y + (dy + h) * s };
            self.label(&rt, &brush, &linea, fila(0.0, 20.0), 13.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            let mut sub = format!("{} · semana {}", distancia(elegido - hoy), semana(elegido));
            if let Some(f) = festivo(elegido) {
                sub = format!("{f} · {sub}");
            }
            self.label(&rt, &brush, &sub, fila(20.0, 16.0), 11.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);

            let y = y + (PIE_H + 8.0) * s;
            let rc = D2D_RECT_F { left: l, top: y, right: r, bottom: y + BOTON_H * s };
            self.hits.push((rc, Hit::Cal(Zona::Avisos)));
            resalte(self, Zona::Avisos, rc, 0.08);
            self.label(&rt, &brush, "Notificaciones", rc, 12.5, 600, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fechas_ida_y_vuelta() {
        assert_eq!(dia_de(1970, 1, 1), 0);
        assert_eq!(dia_de(2000, 3, 1), 11_017);
        for n in (-100_000..100_000).step_by(37) {
            let (a, m, d) = fecha(n);
            assert_eq!(dia_de(a, m, d), n);
        }
        // Martes 22 de diciembre de 2026, semana 52.
        let hoy = dia_de(2026, 12, 22);
        assert_eq!((dia_semana(hoy), semana(hoy)), (1, 52));
        // El 1 de enero de 2027 es viernes: aún semana 53 de 2026.
        assert_eq!(semana(dia_de(2027, 1, 1)), 53);
    }

    #[test]
    fn festivos_de_cada_anyo() {
        // Domingos de Pascua conocidos.
        for (a, m, d) in [(2024, 3, 31), (2025, 4, 20), (2026, 4, 5), (2027, 3, 28)] {
            assert_eq!(pascua(a), dia_de(a, m, d));
        }
        assert_eq!(festivo(dia_de(2026, 4, 3)), Some("Viernes Santo"));
        assert_eq!(festivo(dia_de(2026, 12, 25)), Some("Navidad"));
        assert_eq!(festivo(dia_de(2026, 12, 22)), None);
    }

    #[test]
    fn cambiar_de_mes_cambia_de_anyo() {
        let mut c = Calendario { anyo: 2026, mes: 12, ..Default::default() };
        c.mover(1);
        assert_eq!((c.anyo, c.mes), (2027, 1));
        c.mover(-13);
        assert_eq!((c.anyo, c.mes), (2025, 12));
    }
}
