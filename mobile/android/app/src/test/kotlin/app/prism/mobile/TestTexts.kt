package app.prism.mobile

import app.prism.mobile.i18n.Catalog
import org.json.JSONObject
import java.io.File

/** The real catalogs, merged in the same order as in the app. */
object TestTexts {
    private val repo = File(System.getProperty("prism.repo") ?: "../../..")
    private val order = listOf("one", "few", "many", "other")

    fun load(language: String): Catalog {
        val texts = HashMap<String, Array<String?>>()
        val files = listOf(repo.resolve("app/src/locales/$language.json"), repo.resolve("mobile/i18n/$language.json")) +
            repo.resolve("mobile/i18n/app").listFiles { f -> f.name.endsWith(".$language.json") }.orEmpty().sorted()
        for (f in files) {
            val o = JSONObject(f.readText())
            for (k in o.keys()) {
                texts[k] = when (val v = o.get(k)) {
                    is JSONObject -> Array(4) { if (v.has(order[it])) v.getString(order[it]) else null }
                    else -> arrayOf(v.toString())
                }
            }
        }
        return Catalog(language, texts)
    }

    /** As [load], each text by its forms; `""` is a plain one. [only]: just the catalogs of the phone. */
    fun texts(language: String, only: Boolean = false): Map<String, Map<String, String>> {
        val files = listOfNotNull(repo.resolve("app/src/locales/$language.json").takeIf { !only }, repo.resolve("mobile/i18n/$language.json")) +
            repo.resolve("mobile/i18n/app").listFiles { f -> f.name.endsWith(".$language.json") }.orEmpty().sorted()
        val out = HashMap<String, Map<String, String>>()
        for (f in files) {
            val o = JSONObject(f.readText())
            for (k in o.keys()) out[k] = o.optJSONObject(k)?.let { v -> v.keys().asSequence().associateWith { v.getString(it) } } ?: mapOf("" to o.getString(k))
        }
        return out
    }

    fun phone(language: String) = texts(language, only = true)

    /** What the code shows with `t("…")` and `tk("…")`; the build checks that it is always one plain string. */
    fun used(): Set<String> {
        val call = Regex("""(?<![\w.])tk?\(\s*"((?:[^"\\\n]|\\.)*)"""")
        return repo.resolve("mobile/android/app/src/main/kotlin").walkTopDown().filter { it.extension == "kt" }
            .flatMap { f -> call.findAll(f.readText()).map { it.groupValues[1].replace("\\n", "\n").replace("\\\"", "\"") } }.filter { it.isNotEmpty() }.toSet()
    }

    fun places(text: String): Set<String> = Regex("""\{(\w+)\}""").findAll(text).map { it.groupValues[1] }.toSet()

    val icons: Set<String> by lazy {
        listOf("app/src/design/icons/svg", "mobile/icons").flatMap { repo.resolve(it).list().orEmpty().toList() }
            .filter { it.endsWith(".svg") }.map { it.removeSuffix(".svg") }.toSet()
    }

    fun rust(path: String): String = repo.resolve(path).readText()
}
