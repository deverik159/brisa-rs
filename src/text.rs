//! Idioma, formato de cifras y búsqueda sin acentos.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    pub fn pick(self, es: &'static str, en: &'static str) -> &'static str {
        if self == Lang::Es { es } else { en }
    }
    pub fn of(self, pair: (&'static str, &'static str)) -> &'static str {
        self.pick(pair.0, pair.1)
    }

    pub fn size(self, bytes: u64) -> String {
        let (mut v, mut i) = (bytes as f64, 0);
        let units = ["B", "KB", "MB", "GB", "TB"];
        while v >= 1024.0 && i < units.len() - 1 {
            v /= 1024.0;
            i += 1;
        }
        let s = if i >= 3 && v < 100.0 { format!("{v:.1}") } else { format!("{v:.0}") };
        format!("{} {}", if self == Lang::Es { s.replace('.', ",") } else { s }, units[i])
    }

    pub fn count(self, n: u64, one: (&'static str, &'static str), many: (&'static str, &'static str)) -> String {
        let digits = n.to_string();
        let mut s = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                s.push(if self == Lang::Es { '.' } else { ',' });
            }
            s.push(c);
        }
        format!("{s} {}", self.of(if n == 1 { one } else { many }))
    }
}

/// Minúsculas y sin acentos, para que «configuracion» encuentre «Configuración».
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            '\u{a0}' => ' ',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(Lang::Es.size(1536 * 1024 * 1024), "1,5 GB");
        assert_eq!(Lang::En.size(1536 * 1024 * 1024), "1.5 GB");
        assert_eq!(Lang::En.size(0), "0 B");
        assert_eq!(Lang::Es.count(12345, ("archivo", "file"), ("archivos", "files")), "12.345 archivos");
        assert_eq!(Lang::En.count(1, ("archivo", "file"), ("archivos", "files")), "1 file");
        assert_eq!(fold("Configuración Ñu"), "configuracion nu");
    }
}
