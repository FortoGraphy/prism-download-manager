import PrismShared
import SwiftUI
import UIKit

/// A line (or a few) to write in. An error stands under it, not instead of it.
struct Field: View {
    let label: String
    var prompt: String
    @Binding var text: String
    var icon: String?
    var problem: String?
    /// Links, names of files, passwords: no corrections and capital letters.
    var plain: Bool
    var secret: Bool
    var lines: ClosedRange<Int>
    /// One line that only takes more room when it is long, as a link: the key at the end of the
    /// keyboard ends the writing. In a field of more lines iOS would write a new line instead.
    var single: Bool
    var keyboard: UIKeyboardType
    var submit: SubmitLabel
    var done: () -> Void
    /// The only thing of its panel: the keyboard opens with it.
    var opens = false
    /// What is picked when the writing begins, so that it replaces it.
    var picks = Picks.nothing
    enum Picks {
        case nothing, all
        /// Of a file's name what comes before its ending.
        case name
    }

    init(
        _ label: String, prompt: String = "", text: Binding<String>, icon: String? = nil, problem: String? = nil, plain: Bool = false,
        secret: Bool = false, lines: ClosedRange<Int> = 1...1, single: Bool = false, keyboard: UIKeyboardType = .default,
        submit: SubmitLabel = .done, done: @escaping () -> Void = {}
    ) {
        self.label = label
        self.prompt = prompt
        _text = text
        self.icon = icon
        self.problem = problem
        self.plain = plain
        self.secret = secret
        self.lines = lines
        self.single = single
        self.keyboard = keyboard
        self.submit = submit
        self.done = done
    }

    @Environment(\.theme) private var theme
    @FocusState private var focused: Bool
    @State private var shown = false
    @State private var picked = false

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 10) {
                if let icon { Icon(icon, size: 19).foregroundStyle(theme.text3) }
                input
                    .type(.body)
                    .opacity(readable == nil ? 1 : 0)
                    .overlay(alignment: .leading) {
                        if let readable { Text(readable).type(.body).lineLimit(lines).truncationMode(.middle).frame(maxWidth: .infinity, alignment: .leading).allowsHitTesting(false).accessibilityHidden(true) }
                    }
                    .focused($focused)
                    .keyboardType(keyboard)
                    // Its key writes a new line there, so it must not say "done".
                    .submitLabel(lines.upperBound > 1 && !single ? .return : submit)
                    .autocorrectionDisabled(plain || secret)
                    .textInputAutocapitalization(plain || secret ? .never : .sentences)
                    .onSubmit(done)
                    .accessibilityLabel(label)
                    .accessibilityHint(problem ?? "")
                if secret {
                    trailing(shown ? "eye-off" : "eye", shown ? t("Hide password") : t("Show password")) { shown.toggle() }
                } else if !text.isEmpty, focused {
                    trailing("x-circle", t("Clear")) { text = "" }
                }
            }
            .padding(.leading, 16)
            .padding(.trailing, 6)
            .padding(.vertical, 4)
            .frame(minHeight: 50)
            .background(theme.input, in: shape)
            .overlay(shape.strokeBorder(problem != nil ? theme.danger : focused ? theme.accent : theme.borderStrong, lineWidth: focused ? 1.5 : 1))
            .contentShape(shape)
            .onTapGesture { focused = true }
            .task {
                guard opens else { return }
                // A sheet that is still coming up doesn't take the keyboard.
                try? await Task.sleep(for: .milliseconds(420))
                if !Task.isCancelled { focused = true }
            }
            .onReceive(NotificationCenter.default.publisher(for: UITextField.textDidBeginEditingNotification)) { note in
                guard picks != .nothing, !picked, let field = note.object as? UITextField, field.text == text else { return }
                picked = true
                // After the system has put the cursor in its place.
                Task { @MainActor in
                    guard let end = field.position(from: field.beginningOfDocument, offset: picks == .all ? text.utf16.count : Self.stem(text)) else { return }
                    field.selectedTextRange = field.textRange(from: field.beginningOfDocument, to: end)
                }
            }
            .onChange(of: text) { old, new in
                guard single, Self.ended(old, new) else { return }
                text = old
                focused = false
                done()
            }
            if let problem {
                Text(problem).type(.caption).foregroundStyle(theme.danger).accessibilityHidden(true)
            }
        }
    }

    /// The only thing that came is a new line, wherever the cursor stood. Pasted lines are more than that.
    nonisolated static func ended(_ old: String, _ new: String) -> Bool {
        let same = zip(old, new).prefix { $0 == $1 }.count
        let end = min(zip(old.reversed(), new.reversed()).prefix { $0 == $1 }.count, old.count - same, new.count - same)
        return new.dropFirst(same).dropLast(end) == "\n"
    }

    /// How much of a file's name comes before its ending, as UIKit counts letters. All of it without one.
    nonisolated static func stem(_ name: String) -> Int {
        let ending = (name as NSString).pathExtension
        // "Vol. 2 of the book" has no ending.
        guard !ending.isEmpty, ending.count < 9, !ending.contains(" ") else { return name.utf16.count }
        return (name as NSString).deletingPathExtension.utf16.count
    }

    /// A link while nobody writes in it: "Jaro%20v%20lese" is "Jaro v lese".
    private var readable: String? {
        guard single, !focused, text.contains("%"), let s = text.removingPercentEncoding, s != text, !s.contains(where: \.isNewline) else { return nil }
        return s
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: Look.inner, style: .continuous) }

    @ViewBuilder private var input: some View {
        let hint = Text(prompt.isEmpty ? label : prompt).foregroundStyle(theme.text2)
        if secret, !shown {
            SecureField(text: $text, prompt: hint) { Text(label) }
        } else if lines.upperBound > 1 {
            TextField(text: $text, prompt: hint, axis: .vertical) { Text(label) }.lineLimit(lines).padding(.vertical, 8)
        } else {
            TextField(text: $text, prompt: hint) { Text(label) }
        }
    }

    private func trailing(_ icon: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Icon(icon, size: 19, grows: false).foregroundStyle(theme.text3).frame(width: 44, height: 42).contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityLabel(label)
    }
}

/// Glass on the page, a well in a sheet. Behind the field: it must stay the same field when the
/// setting for glass changes.
private struct FieldBack: ViewModifier {
    @Environment(\.theme) private var theme
    @Environment(\.surface) private var surface

    func body(content: Content) -> some View {
        content.background {
            if surface == .card { Capsule().fill(theme.well) } else { Color.clear.modifier(GlassSurface(kind: .control, shape: Capsule())) }
        }
    }
}

/// Looking for something in a list.
struct SearchField: View {
    let prompt: String
    @Binding var text: String
    /// Set it to put the cursor in.
    var focus: FocusState<Bool>.Binding?
    var close: (() -> Void)?

    init(_ prompt: String, text: Binding<String>, focus: FocusState<Bool>.Binding? = nil, close: (() -> Void)? = nil) {
        self.prompt = prompt
        _text = text
        self.focus = focus
        self.close = close
    }

    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 4) {
            HStack(spacing: 10) {
                Icon("search", size: 19).foregroundStyle(theme.text3)
                field
                if !text.isEmpty {
                    Button { text = "" } label: {
                        Icon("x-circle", size: 19, grows: false).foregroundStyle(theme.text3).frame(width: 44, height: 42).contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle())
                    .accessibilityLabel(t("Clear"))
                }
            }
            .padding(.leading, 15)
            .frame(minHeight: 44)
            .modifier(FieldBack())
            if let close { IconButton("close", t("Close"), kind: .bare) { close() } }
        }
    }

    @ViewBuilder private var field: some View {
        let input = TextField(text: $text, prompt: Text(prompt).foregroundStyle(theme.text2)) { Text(prompt) }
            .type(.body)
            .submitLabel(.search)
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .accessibilityAddTraits(.isSearchField)
        if let focus { input.focused(focus) } else { input }
    }
}
