import Foundation

/// El informe de una exploración, partido en bloques para pintarlo en el teléfono: títulos,
/// párrafos, listas, tablas, código y citas. Es un lector pequeño a propósito: cubre lo que
/// escribe `deck explorar` (`informe_md` en `src/explorar.rs`) y lo que suele escribir Claude.
///
/// El informe puede citar lo captado del aire (indicativos, RDS, morse): todo se trata como texto.
/// El formato en línea (negritas, cursivas, `código`) se aplica al pintar, y los enlaces se
/// pintan como texto sin tocarse (ver `MarkdownEnLinea`).
public enum BloqueMarkdown: Equatable, Sendable {
    case titulo(nivel: Int, texto: String)
    case parrafo(String)
    case lista(ordenada: Bool, elementos: [String])
    case tabla(cabecera: [String], filas: [[String]])
    case codigo(String)
    case cita(String)
    case separador
}

public enum Markdown {
    /// Tope de bloques: un informe enorme no cuelga la pantalla.
    public static let maxBloques = 2000

    public static func bloques(_ texto: String) -> [BloqueMarkdown] {
        let lineas = texto.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        var b: [BloqueMarkdown] = []
        var i = 0
        var parrafo: [String] = []
        func cerrarParrafo() {
            if !parrafo.isEmpty {
                b.append(.parrafo(parrafo.joined(separator: " ")))
                parrafo = []
            }
        }
        while i < lineas.count, b.count < maxBloques {
            let linea = lineas[i]
            let t = linea.trimmingCharacters(in: .whitespaces)
            // Código cercado.
            if t.hasPrefix("```") || t.hasPrefix("~~~") {
                cerrarParrafo()
                let cerca = String(t.prefix(3))
                var codigo: [String] = []
                i += 1
                while i < lineas.count, !lineas[i].trimmingCharacters(in: .whitespaces).hasPrefix(cerca) {
                    codigo.append(lineas[i])
                    i += 1
                }
                b.append(.codigo(codigo.joined(separator: "\n")))
                i += 1
                continue
            }
            if t.isEmpty {
                cerrarParrafo()
                i += 1
                continue
            }
            // Título: de una a seis almohadillas y un espacio.
            if let nivel = nivelDeTitulo(t) {
                cerrarParrafo()
                let resto = t.dropFirst(nivel).trimmingCharacters(in: .whitespaces)
                b.append(.titulo(nivel: nivel, texto: resto.trimmingCharacters(in: CharacterSet(charactersIn: "#")).trimmingCharacters(in: .whitespaces)))
                i += 1
                continue
            }
            if esSeparador(t) {
                cerrarParrafo()
                b.append(.separador)
                i += 1
                continue
            }
            // Tabla: una fila con barras y debajo la de guiones.
            if t.hasPrefix("|") || (t.contains("|") && i + 1 < lineas.count && esFilaDeGuiones(lineas[i + 1])) {
                if i + 1 < lineas.count, esFilaDeGuiones(lineas[i + 1]) {
                    cerrarParrafo()
                    let cabecera = celdas(t)
                    var filas: [[String]] = []
                    i += 2
                    while i < lineas.count {
                        let f = lineas[i].trimmingCharacters(in: .whitespaces)
                        guard !f.isEmpty, f.contains("|") else { break }
                        var c = celdas(f)
                        // Cada fila con tantas celdas como la cabecera.
                        if c.count < cabecera.count { c += Array(repeating: "", count: cabecera.count - c.count) }
                        filas.append(Array(c.prefix(max(cabecera.count, 1))))
                        i += 1
                    }
                    b.append(.tabla(cabecera: cabecera, filas: filas))
                    continue
                }
            }
            if t.hasPrefix(">") {
                cerrarParrafo()
                var cita: [String] = []
                while i < lineas.count {
                    let c = lineas[i].trimmingCharacters(in: .whitespaces)
                    guard c.hasPrefix(">") else { break }
                    cita.append(c.dropFirst().trimmingCharacters(in: .whitespaces))
                    i += 1
                }
                b.append(.cita(cita.joined(separator: " ")))
                continue
            }
            if let (ordenada, primero) = elementoDeLista(t) {
                cerrarParrafo()
                var elementos = [primero]
                i += 1
                while i < lineas.count {
                    let s = lineas[i]
                    let st = s.trimmingCharacters(in: .whitespaces)
                    if let (o, e) = elementoDeLista(st), o == ordenada {
                        elementos.append(e)
                    } else if !st.isEmpty, s.hasPrefix("  ") || s.hasPrefix("\t") {
                        // Continuación (o sublista) del elemento anterior: se junta con él.
                        let extra = elementoDeLista(st).map { "· " + $0.1 } ?? st
                        elementos[elementos.count - 1] += " " + extra
                    } else {
                        break
                    }
                    i += 1
                }
                b.append(.lista(ordenada: ordenada, elementos: elementos))
                continue
            }
            parrafo.append(t)
            i += 1
        }
        cerrarParrafo()
        return b
    }

    static func nivelDeTitulo(_ t: String) -> Int? {
        let n = t.prefix(while: { $0 == "#" }).count
        guard (1...6).contains(n) else { return nil }
        let resto = t.dropFirst(n)
        return resto.isEmpty || resto.first == " " ? n : nil
    }

    static func esSeparador(_ t: String) -> Bool {
        let s = t.replacingOccurrences(of: " ", with: "")
        guard s.count >= 3, let c = s.first, "-*_".contains(c) else { return false }
        return s.allSatisfy { $0 == c }
    }

    static func esFilaDeGuiones(_ linea: String) -> Bool {
        let t = linea.trimmingCharacters(in: .whitespaces)
        guard t.contains("-"), t.contains("|") || t.hasPrefix("-") else { return false }
        return t.allSatisfy { "|-: ".contains($0) }
    }

    static func celdas(_ fila: String) -> [String] {
        var t = fila.trimmingCharacters(in: .whitespaces)
        if t.hasPrefix("|") { t.removeFirst() }
        if t.hasSuffix("|") { t.removeLast() }
        // Una barra escrita como `\|` es parte del texto.
        let marca = "\u{1}"
        return t.replacingOccurrences(of: "\\|", with: marca)
            .components(separatedBy: "|")
            .map { $0.replacingOccurrences(of: marca, with: "|").trimmingCharacters(in: .whitespaces) }
    }

    /// `- x`, `* x`, `+ x` (no ordenada) o `1. x`, `2) x` (ordenada).
    static func elementoDeLista(_ t: String) -> (Bool, String)? {
        for p in ["- ", "* ", "+ "] where t.hasPrefix(p) {
            return (false, String(t.dropFirst(2)).trimmingCharacters(in: .whitespaces))
        }
        let digitos = t.prefix(while: { $0.isNumber })
        guard !digitos.isEmpty, digitos.count <= 3 else { return nil }
        let resto = t.dropFirst(digitos.count)
        guard let c = resto.first, c == "." || c == ")", resto.dropFirst().first == " " else { return nil }
        return (true, String(resto.dropFirst(2)).trimmingCharacters(in: .whitespaces))
    }
}

/// El formato en línea de un bloque (negritas, cursivas, `código`), con los enlaces apagados: su
/// texto se queda y la dirección no se vuelve tocable (el informe puede citar lo del aire).
public enum MarkdownEnLinea {
    public static func atribuido(_ texto: String) -> AttributedString {
        let opciones = AttributedString.MarkdownParsingOptions(allowsExtendedAttributes: false, interpretedSyntax: .inlineOnlyPreservingWhitespace, failurePolicy: .returnPartiallyParsedIfPossible)
        guard var a = try? AttributedString(markdown: texto, options: opciones) else { return AttributedString(texto) }
        for corrida in a.runs where corrida.link != nil {
            a[corrida.range].link = nil
        }
        return a
    }
}

extension Markdown {
    /// ¿Una respuesta de orden parece Markdown (y no JSON ni salida de terminal)? Títulos, tablas,
    /// negritas o una lista de dos o más elementos.
    public static func pareceMarkdown(_ t: String) -> Bool {
        let s = t.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty, s.first != "{", s.first != "[" else { return false }
        let lineas = s.components(separatedBy: "\n")
        let titulo = lineas.contains { nivelDeTitulo($0.trimmingCharacters(in: .whitespaces)) != nil }
        let tabla = zip(lineas, lineas.dropFirst()).contains { $0.contains("|") && esFilaDeGuiones($1) }
        let negrita = s.range(of: #"\*\*[^*\n]+\*\*"#, options: .regularExpression) != nil
        let lista = lineas.filter { elementoDeLista($0.trimmingCharacters(in: .whitespaces)) != nil }.count >= 2
        return titulo || tabla || negrita || lista
    }
}

/// Las escuchas grabadas (`deck escuchar`) que cita un texto de la bitácora o del informe.
public enum Escuchas {
    /// El nombre de una escucha: letras, dígitos, punto, guion y guion bajo, sin punto al principio
    /// y terminado en `.sigmf-data` (la misma regla del deck). Solo eso va a parar a una ruta.
    public static func nombreValido(_ n: String) -> Bool {
        n.utf8.count <= 96 && n.hasSuffix(".sigmf-data") && !n.hasPrefix(".")
            && n.unicodeScalars.allSatisfy { $0.isASCII && (CharacterSet.alphanumerics.contains($0) || "._-".unicodeScalars.contains($0)) }
    }

    /// Los nombres citados, en orden y sin repetir (tope 12).
    public static func citadas(_ texto: String) -> [String] {
        guard let re = try? NSRegularExpression(pattern: #"[A-Za-z0-9_-][A-Za-z0-9._-]{0,84}\.sigmf-data"#) else { return [] }
        var vistos: [String] = []
        for m in re.matches(in: texto, range: NSRange(texto.startIndex..., in: texto)) {
            guard let r = Range(m.range, in: texto) else { continue }
            let n = String(texto[r])
            if nombreValido(n), !vistos.contains(n) { vistos.append(n) }
            if vistos.count >= 12 { break }
        }
        return vistos
    }

    /// El principio de la negativa del deck para lo privado.
    public static let privada = "comunicación privada: solo metadatos"
}
