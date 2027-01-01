import Foundation

/// Sizes, speeds, times: as in `app/src/lib/format.ts`, with the language's own decimal mark and
/// the same words as the Android app.
public enum Format {
    private static let units = ["B", "KB", "MB", "GB", "TB"]

    /// A number and its unit apart, for the big speed next to the prism.
    public static func parts(_ n: UInt64, digits: Int = 1) -> (number: String, unit: String) {
        if n < 1024 { return ("\(n)", "B") }
        var v = Double(n)
        var i = 0
        while v >= 1024, i < units.count - 1 {
            v /= 1024
            i += 1
        }
        // 1023.96 KB would read "1024 KB".
        if v >= 1023.5, i < units.count - 1 {
            v /= 1024
            i += 1
        }
        return (number(v, digits: v >= 99.95 ? 0 : digits), units[i])
    }

    /// The same for a speed: under 1 KB/s nothing worth a number happens.
    public static func speedParts(_ bytesPerSecond: UInt64) -> (number: String, unit: String) {
        if bytesPerSecond < 1024 { return ("0", "KB/s") }
        let p = parts(bytesPerSecond)
        return (p.number, p.unit + "/s")
    }

    public static func bytes(_ n: UInt64?, digits: Int = 1) -> String {
        guard let n else { return "—" }
        let p = parts(n, digits: digits)
        return "\(p.number)\u{A0}\(p.unit)"
    }

    /// "12,4 z 27,0 MB": the unit once when both have the same.
    public static func bytes(_ done: UInt64, of total: UInt64) -> String {
        let (a, b) = (parts(done), parts(total))
        return a.unit == b.unit
            ? t("{done} of {total}", ["done": a.number, "total": bytes(total)])
            : t("{done} of {total}", ["done": bytes(done), "total": bytes(total)])
    }

    public static func speed(_ bytesPerSecond: UInt64?) -> String {
        guard let s = bytesPerSecond, s > 0 else { return "—" }
        return bytes(s) + "/s"
    }

    public static func number(_ v: Double, digits: Int) -> String {
        let text = String(format: "%.\(digits)f", v), mark = Self.mark(Language.shared.code)
        return mark == "." ? text : text.replacingOccurrences(of: ".", with: mark)
    }

    /// Between the whole and its parts. Spanish has a comma in Spain and most of South America and a point in
    /// Mexico, so there the phone decides, when its region speaks Spanish too.
    static func mark(_ code: String, phone: Locale = .current) -> String {
        switch code {
        case "cs", "id": ","
        case "es": phone.language.languageCode?.identifier == "es" ? phone.decimalSeparator ?? "," : ","
        default: "."
        }
    }

    /// "45 %" where a space belongs before the sign.
    public static func sign(percent whole: Int) -> String { ["cs", "es"].contains(Language.shared.code) ? "\(whole)\u{A0}%" : "\(whole)%" }

    public static func percent(_ fraction: Double?) -> String {
        guard let f = fraction, f.isFinite else { return "—" }
        // Never "100 %" before it is really there.
        return sign(percent: f >= 1 ? 100 : min(99, Int(max(0, f) * 100)))
    }

    /// "42 s", "4 min 5 s", "2 h 7 min", "3 d 4 h".
    public static func duration(_ secs: UInt64?) -> String {
        guard let s = secs else { return "—" }
        if s < 60 { return t("{count} s", ["count": s]) }
        let m = s / 60
        if m < 60 { return t("{minutes} min {seconds} s", ["minutes": m, "seconds": s % 60]) }
        let h = m / 60
        if h < 24 { return t("{hours} h {minutes} min", ["hours": h, "minutes": m % 60]) }
        return t("{days} d {hours} h", ["days": h / 24, "hours": h % 24])
    }

    /// "4 min": one unit, for rows of a list.
    public static func eta(_ secs: UInt64?) -> String {
        guard let s = secs else { return "—" }
        if s < 60 { return t("{count} s", ["count": s]) }
        if s < 3600 { return t("{count} min", ["count": (s + 30) / 60]) }
        if s < 48 * 3600 { return t("{count} h", ["count": (s + 1800) / 3600]) }
        return t("{count} d", ["count": (min(s, 1 << 40) + 43200) / 86400])
    }

    /// Media length: "4:05", "1:02:03".
    public static func clock(_ secs: Double?) -> String {
        guard let secs, secs.isFinite, secs < 1e9 else { return "" }
        let s = UInt64(max(0, secs).rounded())
        let (h, m) = (s / 3600, s % 3600 / 60)
        return h > 0 ? "\(h):\(two(m)):\(two(s % 60))" : "\(m):\(two(s % 60))"
    }

    private static func two(_ n: UInt64) -> String { n < 10 ? "0\(n)" : "\(n)" }

    /// "Today 14:05", "Yesterday 9:30", "3 Dec", "3 Dec 2025". `ms`: since 1970, as in the core.
    public static func date(_ ms: Int64?, now: Date = Date()) -> String {
        guard let ms, ms > 0 else { return "—" }
        let d = Date(timeIntervalSince1970: Double(ms) / 1000)
        let calendar = Calendar.current
        let locale = Language.shared.locale
        let time = d.formatted(Date.FormatStyle(date: .omitted, time: .shortened, locale: locale))
        if calendar.isDate(d, inSameDayAs: now) { return t("Today {time}", ["time": time]) }
        if let y = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(d, inSameDayAs: y) {
            return t("Yesterday {time}", ["time": time])
        }
        let sameYear = calendar.component(.year, from: d) == calendar.component(.year, from: now)
        if Language.shared.code == "cs" {
            let c = calendar.dateComponents([.day, .month, .year], from: d)
            return "\(c.day ?? 0).\u{A0}\(c.month ?? 0)." + (sameYear ? "" : "\u{A0}\(c.year ?? 0)")
        }
        let style = Date.FormatStyle(locale: locale).day().month(.abbreviated)
        return d.formatted(sameYear ? style : style.year())
    }

    /// "just now", "5 min ago", then the date.
    public static func ago(_ ms: Int64, now: Date = Date()) -> String {
        let secs = max(0, now.timeIntervalSince1970 - Double(ms) / 1000)
        if secs < 60 { return t("just now") }
        if secs < 3600 { return t("{count} min ago", ["count": Int(secs / 60)]) }
        return date(ms, now: now)
    }

    /// Several short facts on one line: "45 % · 12,4 z 27,0 MB · 3,2 MB/s".
    public static func line(_ parts: String?...) -> String {
        parts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }
}
