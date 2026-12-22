//! Lo que el buscador del menú de inicio sabe además de apps y archivos: las páginas de la
//! Configuración de Windows y el cambio de unidades («10 km a millas», «70 f a c»).

/// (nombre, otras palabras por las que se busca, dirección, símbolo)
pub const AJUSTES: [(&str, &str, &str, char); 26] = [
    ("Bluetooth y dispositivos", "auriculares raton teclado headphones devices", "ms-settings:bluetooth", '\u{E702}'),
    ("Wi-Fi", "red internet inalambrica wireless", "ms-settings:network-wifi", '\u{E701}'),
    ("Red e internet", "conexion ethernet ip dns network", "ms-settings:network", '\u{E774}'),
    ("VPN", "red privada", "ms-settings:network-vpn", '\u{E705}'),
    ("Zona con cobertura inalámbrica", "compartir internet movil hotspot", "ms-settings:network-mobilehotspot", '\u{E88A}'),
    ("Pantalla", "resolucion escala monitor hz display brillo", "ms-settings:display", '\u{E7F4}'),
    ("Luz nocturna", "azul noche night light", "ms-settings:nightlight", '\u{E793}'),
    ("Sonido", "volumen altavoz audio salida sound", "ms-settings:sound", '\u{E767}'),
    ("Micrófono", "privacidad permiso microphone", "ms-settings:privacy-microphone", '\u{E720}'),
    ("Cámara", "privacidad permiso webcam camera", "ms-settings:privacy-webcam", '\u{E722}'),
    ("Notificaciones de Windows", "avisos no molestar notifications", "ms-settings:notifications", '\u{EA8F}'),
    ("Energía y suspensión", "bateria apagar pantalla power sleep battery", "ms-settings:powersleep", '\u{E945}'),
    ("Almacenamiento", "disco espacio limpiar storage", "ms-settings:storagesense", '\u{EDA2}'),
    ("Aplicaciones instaladas", "desinstalar programas quitar uninstall apps", "ms-settings:appsfeatures", '\u{E71D}'),
    ("Aplicaciones predeterminadas", "navegador abrir con default apps", "ms-settings:defaultapps", '\u{E8E5}'),
    ("Aplicaciones de inicio", "arranque programas startup", "ms-settings:startupapps", '\u{E7B5}'),
    ("Fondo de pantalla", "personalizar wallpaper background", "ms-settings:personalization-background", '\u{E8B9}'),
    ("Colores de Windows", "tema oscuro claro modo colors theme", "ms-settings:colors", '\u{E790}'),
    ("Windows Update", "actualizaciones actualizar parches updates", "ms-settings:windowsupdate", '\u{E895}'),
    ("Fecha y hora", "reloj zona horaria date time", "ms-settings:dateandtime", '\u{E823}'),
    ("Idioma y región", "teclado escribir language keyboard", "ms-settings:regionlanguage", '\u{F2B7}'),
    ("Ratón", "puntero velocidad mouse", "ms-settings:mousetouchpad", '\u{E962}'),
    ("Impresoras y escáneres", "imprimir printers scanners", "ms-settings:printers", '\u{E749}'),
    ("Cuentas de Windows", "usuario contraseña pin huella account password sign-in", "ms-settings:signinoptions", '\u{E77B}'),
    ("Información del sistema", "version procesador memoria nombre pc about", "ms-settings:about", '\u{E946}'),
    ("Modo de juego", "gaming fps game mode", "ms-settings:gaming-gamemode", '\u{E7FC}'),
];

/// (nombres, tipo de medida, cuánto vale en la unidad base, símbolo)
const UNIDADES: &[(&[&str], u8, f64, &str)] = &[
    (&["mm", "milimetro", "milimetros"], 0, 0.001, "mm"),
    (&["cm", "centimetro", "centimetros"], 0, 0.01, "cm"),
    (&["m", "metro", "metros"], 0, 1.0, "m"),
    (&["km", "kilometro", "kilometros"], 0, 1000.0, "km"),
    (&["in", "pulgada", "pulgadas", "inch", "inches"], 0, 0.0254, "in"),
    (&["ft", "pie", "pies", "foot", "feet"], 0, 0.3048, "ft"),
    (&["yd", "yarda", "yardas"], 0, 0.9144, "yd"),
    (&["mi", "milla", "millas", "mile", "miles"], 0, 1609.344, "mi"),
    (&["g", "gramo", "gramos"], 1, 1.0, "g"),
    (&["kg", "kilo", "kilos"], 1, 1000.0, "kg"),
    (&["lb", "lbs", "libra", "libras", "pound", "pounds"], 1, 453.592_37, "lb"),
    (&["oz", "onza", "onzas", "ounce", "ounces"], 1, 28.349_523_125, "oz"),
    (&["ml", "mililitro", "mililitros"], 2, 0.001, "ml"),
    (&["l", "litro", "litros"], 2, 1.0, "l"),
    (&["gal", "galon", "galones", "gallon", "gallons"], 2, 3.785_411_784, "gal"),
    // Como los cuenta Windows: de 1024 en 1024.
    (&["b", "byte", "bytes"], 3, 1.0, "B"),
    (&["kb"], 3, 1024.0, "KB"),
    (&["mb", "mega", "megas"], 3, 1_048_576.0, "MB"),
    (&["gb", "giga", "gigas"], 3, 1_073_741_824.0, "GB"),
    (&["tb", "tera", "teras"], 3, 1_099_511_627_776.0, "TB"),
    (&["s", "segundo", "segundos"], 4, 1.0, "s"),
    (&["min", "minuto", "minutos"], 4, 60.0, "min"),
    (&["h", "hora", "horas"], 4, 3600.0, "h"),
    (&["dia", "dias"], 4, 86400.0, "días"),
    (&["km/h", "kmh"], 5, 1.0, "km/h"),
    (&["mph"], 5, 1.609_344, "mph"),
    (&["m/s"], 5, 3.6, "m/s"),
    // Las temperaturas no se multiplican: ver `convertir`.
    (&["c", "ºc", "°c", "celsius"], 6, 0.0, "°C"),
    (&["f", "ºf", "°f", "fahrenheit"], 6, 1.0, "°F"),
];

/// «10 km a millas»: el resultado con su unidad. `t` llega en minúsculas y sin acentos.
pub fn convertir(t: &str) -> Option<String> {
    let t = t.trim();
    let fin = t.find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.' || c == '-'))?;
    let n: f64 = t[..fin].replace(',', ".").parse().ok()?;
    let mut p = t[fin..].split_whitespace();
    let (de, nexo, a) = (p.next()?, p.next()?, p.next()?);
    if p.next().is_some() || !["a", "en", "to", "="].contains(&nexo) {
        return None;
    }
    let unidad = |x: &str| UNIDADES.iter().find(|u| u.0.contains(&x));
    let (de, a) = (unidad(de)?, unidad(a)?);
    if de.1 != a.1 || de.3 == a.3 {
        return None;
    }
    let v = match (de.1, de.3) {
        (6, "°C") => n * 9.0 / 5.0 + 32.0,
        (6, _) => (n - 32.0) * 5.0 / 9.0,
        _ => n * de.2 / a.2,
    };
    // Unas cuatro cifras que cuenten, también en los números pequeños.
    let dec = if v == 0.0 { 0 } else { (3 - v.abs().log10().floor() as i32).clamp(0, 8) as usize };
    let mut s = format!("{v:.dec$}");
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    Some(format!("{} {}", s.replace('.', ","), a.3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unidades() {
        for (t, r) in [
            ("10 km a millas", "6,214 mi"),
            ("5,5 pies en m", "1,676 m"),
            ("70f a c", "21,11 °C"),
            ("-40 c a f", "-40 °F"),
            ("2 gb a mb", "2048 MB"),
            ("90 min en h", "1,5 h"),
            ("1 mm en km", "0,000001 km"),
            ("0 kg a lb", "0 lb"),
        ] {
            assert_eq!(convertir(t).as_deref(), Some(r), "{t}");
        }
        for no in ["10 km", "10 km a kg", "km a m", "10 km a km", "1 a 2", "7 zip a c", "10 m a cm ya"] {
            assert_eq!(convertir(no), None, "{no}");
        }
    }
}
