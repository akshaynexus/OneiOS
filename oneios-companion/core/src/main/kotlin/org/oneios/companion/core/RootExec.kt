package org.oneios.companion.core

/** What running one [RootScript] produced. [error] is set when su could not start, timed out, or was killed. */
data class ExecResult(val exitCode: Int?, val output: String, val error: String? = null) {
    val refused: String? get() = RootOutput.parse(output).refused
    val results: Map<String, String> get() = RootOutput.parse(output).results
    val ok: Boolean get() = error == null && exitCode == 0 && refused == null
    /** One line for a stage's detail when something went wrong. */
    fun problem(): String = error ?: refused ?: "exit ${exitCode ?: "?"}: " + output.lines().lastOrNull { it.isNotBlank() }.orEmpty().take(160)
}

/** Runs a root script and returns when it ends. The Android app implements it with `su`; the tests with a fake. */
fun interface RootExec {
    fun run(script: RootScript, onLine: (String) -> Unit): ExecResult
}
