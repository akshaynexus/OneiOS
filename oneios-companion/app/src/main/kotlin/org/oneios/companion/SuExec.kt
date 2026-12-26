package org.oneios.companion

import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import org.oneios.companion.core.ExecResult
import org.oneios.companion.core.Preflight
import org.oneios.companion.core.RootExec
import org.oneios.companion.core.RootScript

/**
 * Runs a [RootScript] as `su -c "sh -c '<script>'"` with stdin closed at once (see Preflight.suCommand for why one argument,
 * not stdin). stdout and stderr arrive merged, line by line. Call off the main thread. [untested on a phone]
 */
class SuExec(private val timeoutMs: Long = 10 * 60_000L) : RootExec {
    override fun run(script: RootScript, onLine: (String) -> Unit): ExecResult =
        stream(script, { p -> p.outputStream.close() }) { _, l -> onLine(l) }

    /** Like [run], with [feed] writing the script's stdin on a thread of its own; [onLine] may close that stdin. */
    fun stream(script: RootScript, feed: (Process) -> Unit, onLine: (Process, String) -> Unit): ExecResult {
        val cmd = try { Preflight.suCommand(script) } catch (e: IllegalArgumentException) {
            return ExecResult(null, "", "script refused: ${e.message}")
        }
        val p = try {
            ProcessBuilder("su", "-c", cmd).redirectErrorStream(true).start()
        } catch (e: IOException) {
            return ExecResult(null, "", "su could not be started: ${e.message}")
        }
        var fed: Throwable? = null
        val feeder = thread(name = "su-in", isDaemon = true) {
            runCatching { feed(p) }.onFailure { fed = it; runCatching { p.outputStream.close() } }
        }
        val out = StringBuilder()
        val reader = thread(name = "su-out", isDaemon = true) {
            runCatching {
                p.inputStream.bufferedReader().forEachLine { l ->
                    synchronized(out) { if (out.length < 400_000) out.append(l).append('\n') }
                    onLine(p, l)
                }
            }
        }
        if (!p.waitFor(timeoutMs, TimeUnit.MILLISECONDS)) {
            p.destroyForcibly()
            reader.join(2000)
            return ExecResult(null, synchronized(out) { out.toString() }, "timed out after ${timeoutMs / 1000} s")
        }
        reader.join(5000)
        feeder.join(5000)
        val text = synchronized(out) { out.toString() }
        // Root's own words say more than a broken pipe; the feed's failure counts when root said nothing.
        val broken = fed?.takeIf { p.exitValue() == 0 }?.let { it.message ?: "the file could not be sent" }
        return ExecResult(p.exitValue(), text, broken)
    }
}

/** The app's log of everything root printed this run (Logs screen). */
object AppLog {
    private val lines = ArrayDeque<String>()
    @Synchronized fun add(s: String) { if (lines.size >= 800) lines.removeFirst(); lines.addLast(s.take(600)) }
    @Synchronized fun text(): String = lines.joinToString("\n")
    @Synchronized fun clear() = lines.clear()
}

/** Wraps a [RootExec] so every script's first line and every output line land in [AppLog]. */
class LoggingExec(private val inner: RootExec) : RootExec {
    override fun run(script: RootScript, onLine: (String) -> Unit): ExecResult {
        AppLog.add("# " + script.text.lineSequence().firstOrNull { it.isNotBlank() }.orEmpty().take(120))
        val r = inner.run(script) { AppLog.add(it); onLine(it) }
        r.error?.let { AppLog.add("! $it") }
        AppLog.add("# exit ${r.exitCode ?: "none"}")
        return r
    }
}

/** The one way every screen reaches root. */
internal object Root {
    var exec: RootExec = LoggingExec(SuExec())
}
