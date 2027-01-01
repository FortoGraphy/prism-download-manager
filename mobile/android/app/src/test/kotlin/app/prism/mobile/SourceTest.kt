package app.prism.mobile

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test

/** Mistakes that only show on the screen and that the sources can tell. */
class SourceTest {
    /**
     * Two references to a function inside a composable are equal although the function holds other
     * values by now, so Compose keeps the old one: after "Rename" the rows of the sheet deleted and
     * moved the file by its old name. A lambda is new when what it holds is new.
     */
    @Test fun composablesHandOutNoReferencesToTheirOwnFunctions() {
        val own = Regex("""^ {4,}(?:suspend )?fun ([a-z]\w*)\(""", RegexOption.MULTILINE)
        val used = Regex("""(?<![\w)>:])::([a-z]\w*)""")
        val whole = Regex("""^@Composable\s(?:.*\n)+?^}""", RegexOption.MULTILINE)
        val wrong = File("src/main/kotlin").walkTopDown().filter { it.extension == "kt" }.flatMap { f ->
            whole.findAll(f.readText()).flatMap { c ->
                val inside = own.findAll(c.value).map { it.groupValues[1] }.toSet()
                used.findAll(c.value).map { it.groupValues[1] }.filter { it in inside }.map { "${f.name}: ::$it" }
            }
        }.toList()
        assertEquals(emptyList<String>(), wrong)
    }
}
