package prism;

import groovy.json.JsonSlurper;
import org.gradle.api.DefaultTask;
import org.gradle.api.GradleException;
import org.gradle.api.file.ConfigurableFileCollection;
import org.gradle.api.file.DirectoryProperty;
import org.gradle.api.tasks.*;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.*;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Merges the JSON catalogs into one small binary file per language (`i18n/cs.bin`, read by
 * `I18n.kt`) and checks them against the code. Later catalogs win:
 * app/src/locales → mobile/i18n → mobile/i18n/app/*.
 *
 * The build fails when a text used in the code has no Czech, when a key can't be read (built
 * from pieces), when a Czech plural has no English forms, and when a language has no catalog at
 * all. Whether the other languages have every text is checked by `I18nTest` and mobile/tools/i18n.py.
 */
@CacheableTask
public abstract class MergeTexts extends DefaultTask {
    private static final List<String> LANGUAGES = List.of("cs", "en", "es", "id", "zh");
    private static final List<String> FORMS = List.of("one", "few", "many", "other");
    /** `t("…")` and `tk("…")` with a plain string. */
    private static final Pattern CALL = Pattern.compile("(?<![\\w.])tk?\\(\\s*(\"((?:[^\"\\\\\\n]|\\\\.)*)\"\\s*(\\+)?)");

    /** `t(if (…) "a" else "b")`: neither text would be checked. */
    private static final Pattern CHOICE = Pattern.compile("(?<![\\w.])tk?\\(\\s*(?:if|when)\\b");

    /** Catalogs named `cs.json`, `en.json` or `<part>.cs.json`, in the order they are merged. */
    @InputFiles @PathSensitive(PathSensitivity.RELATIVE)
    public abstract ConfigurableFileCollection getCatalogs();

    @InputFiles @PathSensitive(PathSensitivity.RELATIVE)
    public abstract ConfigurableFileCollection getCode();

    @OutputDirectory
    public abstract DirectoryProperty getOut();

    @TaskAction
    public void merge() throws IOException {
        Map<String, Map<String, Object>> all = new HashMap<>();
        List<String> problems = new ArrayList<>();
        for (String lang : LANGUAGES) {
            Map<String, Object> merged = new TreeMap<>();
            Map<String, String> from = new HashMap<>();
            for (File f : getCatalogs().getFiles()) {
                if (!f.getName().equals(lang + ".json") && !f.getName().endsWith("." + lang + ".json")) continue;
                boolean part = f.getName().endsWith("." + lang + ".json");
                Object parsed;
                try {
                    parsed = new JsonSlurper().parse(f, "UTF-8");
                } catch (RuntimeException e) {
                    throw new GradleException(f + " isn't valid JSON: " + e.getMessage(), e);
                }
                for (Map.Entry<?, ?> e : ((Map<?, ?>) parsed).entrySet()) {
                    String key = (String) e.getKey();
                    Object old = merged.put(key, e.getValue());
                    String before = from.put(key, part ? f.getName() : "");
                    // Two parts of the app must not translate the same text differently.
                    if (part && before != null && !before.isEmpty() && !Objects.equals(old, e.getValue()))
                        problems.add("\"" + key + "\" is different in " + before + " and " + f.getName());
                }
            }
            all.put(lang, merged);
        }
        Map<String, Object> cs = all.get("cs"), en = all.get("en");
        for (File f : getCode().getFiles()) {
            if (f.getName().endsWith(".kt")) check(f, cs, problems);
        }
        for (Map.Entry<String, Object> e : cs.entrySet())
            if (e.getValue() instanceof Map && !(en.get(e.getKey()) instanceof Map))
                problems.add("\"" + e.getKey() + "\" has Czech plurals but no English ones");
        for (String lang : LANGUAGES) if (all.get(lang).isEmpty()) problems.add("there is no catalog for " + lang);
        if (!problems.isEmpty())
            throw new GradleException("Texts (add them to mobile/i18n/app/<part>.cs.json, see mobile/android/README.md):\n  "
                    + String.join("\n  ", problems));
        File dir = new File(getOut().get().getAsFile(), "i18n");
        dir.mkdirs();
        for (String lang : LANGUAGES) write(new File(dir, lang + ".bin"), all.get(lang));
    }

    private static void check(File f, Map<String, Object> cs, List<String> problems) throws IOException {
        String code = Files.readString(f.toPath(), StandardCharsets.UTF_8);
        Matcher m = CALL.matcher(code);
        while (m.find()) {
            String raw = m.group(2);
            String at = f.getName() + ":" + line(code, m.start());
            if (m.group(3) != null || raw.replace("\\$", "").contains("$")) {
                problems.add(at + ": a text must be one plain string: " + raw);
                continue;
            }
            String key = unescape(raw);
            if (!key.isEmpty() && !cs.containsKey(key)) problems.add(at + ": no Czech for \"" + key + "\"");
        }
        Matcher c = CHOICE.matcher(code);
        while (c.find()) problems.add(f.getName() + ":" + line(code, c.start()) + ": write the choice outside: if (…) t(\"a\") else t(\"b\")");
    }

    private static int line(String code, int at) {
        return 1 + (int) code.substring(0, at).chars().filter(c -> c == '\n').count();
    }

    private static String unescape(String s) {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c != '\\') {
                b.append(c);
                continue;
            }
            char n = s.charAt(++i);
            switch (n) {
                case 'n' -> b.append('\n');
                case 't' -> b.append('\t');
                case 'u' -> {
                    b.append((char) Integer.parseInt(s.substring(i + 1, i + 5), 16));
                    i += 4;
                }
                default -> b.append(n);
            }
        }
        return b.toString();
    }

    /** Count, then for each text: key, a mask of plural forms (0 = one plain text), the texts. */
    private static void write(File f, Map<String, Object> texts) throws IOException {
        try (DataOutputStream o = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(f)))) {
            o.writeInt(texts.size());
            for (Map.Entry<String, Object> e : texts.entrySet()) {
                o.writeUTF(e.getKey());
                if (e.getValue() instanceof Map<?, ?> forms) {
                    int mask = 0;
                    for (int i = 0; i < FORMS.size(); i++) if (forms.containsKey(FORMS.get(i))) mask |= 1 << i;
                    o.writeByte(mask);
                    for (String form : FORMS) if (forms.containsKey(form)) o.writeUTF((String) forms.get(form));
                } else {
                    o.writeByte(0);
                    o.writeUTF(String.valueOf(e.getValue()));
                }
            }
        }
    }
}
