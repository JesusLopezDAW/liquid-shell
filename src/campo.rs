//! Cuadro de texto de una línea: cursor, selección, palabras y deshacer, como los de Windows.
//! Solo lleva el texto; dibujarlo y leer el teclado es cosa de quien lo usa.

use std::ops::Range;

/// Más largo no hace falta para buscar.
const MAX: usize = 200;
const MAX_PASOS: usize = 100;

/// Texto, cursor y ancla de un momento (para deshacer).
type Foto = (Vec<char>, usize, usize);

#[derive(Default)]
pub struct Campo {
    letras: Vec<char>,
    cursor: usize,
    /// Donde empezó la selección; igual que el cursor si no hay nada seleccionado.
    ancla: usize,
    atras: Vec<Foto>,
    adelante: Vec<Foto>,
    /// Letras seguidas: se deshacen juntas.
    tecleando: bool,
}

impl Campo {
    pub fn texto(&self) -> String {
        self.letras.iter().collect()
    }

    /// El texto hasta la letra `n` (para medir dónde cae).
    pub fn hasta(&self, n: usize) -> String {
        self.letras.iter().take(n).collect()
    }

    pub fn len(&self) -> usize {
        self.letras.len()
    }

    pub fn vacio(&self) -> bool {
        self.letras.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn seleccion(&self) -> Range<usize> {
        self.cursor.min(self.ancla)..self.cursor.max(self.ancla)
    }

    pub fn seleccionado(&self) -> String {
        self.letras[self.seleccion()].iter().collect()
    }

    /// Lo deja como nuevo, sin nada que deshacer.
    pub fn reiniciar(&mut self) {
        *self = Self::default();
    }

    fn foto(&self) -> Foto {
        (self.letras.clone(), self.cursor, self.ancla)
    }

    fn apuntar(&mut self) {
        let f = self.foto();
        self.atras.push(f);
        if self.atras.len() > MAX_PASOS {
            self.atras.remove(0);
        }
        self.adelante.clear();
    }

    fn quitar(&mut self, r: Range<usize>) {
        self.cursor = r.start;
        self.ancla = r.start;
        self.letras.drain(r);
    }

    /// Escribe en el cursor, encima de lo seleccionado. Un pegado de varias líneas queda en una.
    pub fn escribir(&mut self, t: &str) {
        let sel = self.seleccion();
        let sitio = MAX.saturating_sub(self.letras.len() - sel.len());
        let t: Vec<char> = t.trim_end_matches(['\r', '\n']).chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control()).take(sitio).collect();
        if t.is_empty() {
            return;
        }
        let tecla = t.len() == 1;
        if !(tecla && self.tecleando && sel.is_empty() && t[0] != ' ') {
            self.apuntar();
        }
        self.quitar(sel);
        let n = self.cursor;
        self.cursor += t.len();
        self.ancla = self.cursor;
        self.letras.splice(n..n, t);
        self.tecleando = tecla;
    }

    /// Retroceso (`atras`) o Supr; con `palabra`, la palabra entera. `false` si no había nada.
    pub fn borrar(&mut self, atras: bool, palabra: bool) -> bool {
        let mut r = self.seleccion();
        if r.is_empty() {
            let n = self.paso(atras, palabra);
            r = n.min(self.cursor)..n.max(self.cursor);
        }
        if r.is_empty() {
            return false;
        }
        self.apuntar();
        self.tecleando = false;
        self.quitar(r);
        true
    }

    pub fn limpiar(&mut self) {
        self.todo();
        self.borrar(true, false);
    }

    /// Lleva el cursor a `n`; con `sel`, extendiendo la selección.
    pub fn ir(&mut self, n: usize, sel: bool) {
        self.cursor = n.min(self.letras.len());
        if !sel {
            self.ancla = self.cursor;
        }
        self.tecleando = false;
    }

    /// Flechas izquierda y derecha. Sin Mayús y con algo seleccionado, va a ese extremo.
    pub fn flecha(&mut self, izquierda: bool, palabra: bool, sel: bool) {
        let r = self.seleccion();
        let n = if !sel && !palabra && !r.is_empty() {
            if izquierda { r.start } else { r.end }
        } else {
            self.paso(izquierda, palabra)
        };
        self.ir(n, sel);
    }

    /// Posición una letra o una palabra más allá del cursor.
    fn paso(&self, izquierda: bool, palabra: bool) -> usize {
        let (l, mut n) = (&self.letras, self.cursor);
        if !palabra {
            return if izquierda { n.saturating_sub(1) } else { (n + 1).min(l.len()) };
        }
        if izquierda {
            while n > 0 && l[n - 1] == ' ' {
                n -= 1;
            }
            let es = n > 0 && l[n - 1].is_alphanumeric();
            while n > 0 && l[n - 1] != ' ' && l[n - 1].is_alphanumeric() == es {
                n -= 1;
            }
        } else {
            let es = n < l.len() && l[n].is_alphanumeric();
            while n < l.len() && l[n] != ' ' && l[n].is_alphanumeric() == es {
                n += 1;
            }
            while n < l.len() && l[n] == ' ' {
                n += 1;
            }
        }
        n
    }

    pub fn todo(&mut self) {
        self.ancla = 0;
        self.cursor = self.letras.len();
        self.tecleando = false;
    }

    /// Doble clic: selecciona la palabra donde está `n`.
    pub fn palabra(&mut self, n: usize) {
        let l = &self.letras;
        if l.is_empty() {
            return;
        }
        let i = n.min(l.len() - 1);
        let es = l[i].is_alphanumeric();
        let (mut a, mut b) = (i, i + 1);
        while a > 0 && l[a - 1].is_alphanumeric() == es {
            a -= 1;
        }
        while b < l.len() && l[b].is_alphanumeric() == es {
            b += 1;
        }
        self.ancla = a;
        self.cursor = b;
        self.tecleando = false;
    }

    /// Ctrl+Z y Ctrl+Y.
    pub fn deshacer(&mut self, rehacer: bool) {
        let ahora = self.foto();
        let (de, a) = if rehacer { (&mut self.adelante, &mut self.atras) } else { (&mut self.atras, &mut self.adelante) };
        let Some((letras, cursor, ancla)) = de.pop() else { return };
        a.push(ahora);
        (self.letras, self.cursor, self.ancla, self.tecleando) = (letras, cursor, ancla, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn con(t: &str) -> Campo {
        let mut c = Campo::default();
        c.escribir(t);
        c
    }

    #[test]
    fn seleccionar_todo_y_escribir_encima() {
        let mut c = con("visual studio");
        c.todo();
        assert_eq!(c.seleccionado(), "visual studio");
        c.escribir("p");
        c.escribir("a");
        assert_eq!((c.texto().as_str(), c.cursor()), ("pa", 2));
        c.deshacer(false);
        assert_eq!(c.seleccionado(), "visual studio");
        c.deshacer(true);
        assert_eq!(c.texto(), "pa");
    }

    #[test]
    fn por_palabras() {
        let mut c = con("uno dos-tres  cuatro");
        c.flecha(true, true, true);
        assert_eq!(c.seleccionado(), "cuatro");
        c.borrar(true, false);
        c.borrar(true, true);
        assert_eq!(c.texto(), "uno dos-");
        c.ir(0, false);
        c.borrar(false, true);
        assert_eq!(c.texto(), "dos-");
        c.palabra(1);
        assert_eq!(c.seleccionado(), "dos");
    }

    #[test]
    fn flechas_y_extremos() {
        let mut c = con("año");
        c.flecha(true, false, true);
        c.flecha(true, false, true);
        assert_eq!(c.seleccion(), 1..3);
        c.flecha(true, false, false);
        assert_eq!((c.cursor(), c.seleccion().is_empty()), (1, true));
        c.ir(99, false);
        c.flecha(false, false, false);
        assert_eq!(c.cursor(), 3);
        assert!(!c.borrar(false, false) && c.borrar(true, false));
    }

    #[test]
    fn pegar() {
        let mut c = con("a\tb\r\nc\r\n");
        assert_eq!(c.texto(), "a b  c");
        c.escribir(&"x".repeat(500));
        assert_eq!(c.len(), MAX);
        c.limpiar();
        assert!(c.vacio());
        c.palabra(3);
        c.deshacer(true);
        c.deshacer(false);
        assert_eq!(c.len(), MAX);
    }
}
