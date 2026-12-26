package org.oneios.companion.core

import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.security.MessageDigest
import kotlin.concurrent.thread

/**
 * The setup against the real root script and a stand-in runtime, in the sandbox tools/setup-root-test.sh makes.
 * Arguments: the root script, the runtime's plain tar. Never run it on a phone.
 */
fun main(args: Array<String>) {
    val (script, tar) = args
    val sha = MessageDigest.getInstance("SHA-256").digest(File(script).readBytes()).joinToString("") { "%02x".format(it) }
    val name = "oneios-runtime-9.9.9-arm64.tar.zst"
    val base = "https://github.com/${RuntimeRelease.REPO}/releases/download/v9.9.9/$name"
    val io = object : SetupIo {
        override val stopped = false
        override fun bundled() = BundledScript(script, sha)
        override fun text(url: String) = if (url == RuntimeRelease.LATEST)
            "{\"assets\":[{\"name\":\"$name\",\"size\":1,\"browser_download_url\":\"$base\"},{\"name\":\"$name.sha256\",\"size\":1,\"browser_download_url\":\"$base.sha256\"}]}" else "0".repeat(64)
        override fun runtimeTar(release: RuntimeRelease, sha256: String, progress: (Long) -> Unit): () -> InputStream = { File(tar).inputStream().buffered() }
        override fun root(script: RootScript, feed: ((OutputStream) -> Unit)?) = go(script, { p -> p.outputStream.use { o -> feed?.invoke(o) } }) { _, _ -> }
        override fun tool(script: RootScript, request: String, cancel: String, onLine: (String) -> Boolean) =
            go(script, { p -> p.outputStream.write((request + "\n").toByteArray()); p.outputStream.flush() }) { p, l -> if (onLine(l)) p.outputStream.close() }
        private fun go(s: RootScript, feed: (Process) -> Unit, line: (Process, String) -> Unit): ExecResult {
            val p = ProcessBuilder("sh", "-c", s.text).redirectErrorStream(true).start()
            val t = thread { runCatching { feed(p) } }
            val out = StringBuilder()
            p.inputStream.bufferedReader().forEachLine { out.append(it).append('\n'); line(p, it) }
            t.join()
            val r = ExecResult(p.waitFor(), out.toString())
            println("  " + s.text.lines().last { it.isNotBlank() }.take(110) + " -> " + (r.output.lines().lastOrNull { it.startsWith("@@") } ?: "exit ${r.exitCode}").take(150))
            return r
        }
    }
    val e = runCatching { SetupFlow(io, IosChoice.IOS_27_3) {}.run() }.exceptionOrNull()
    val st = RootStatus.parse(io.root(SwitchCommand.status(), null).output)
    println("runtime ${st.runtime}, image ${st.image}")
    val good = e == null && st.runtime == "9.9.9" && st.image == "27.3 (24C69)"
    println(if (good) "ALL PASSED" else "FAILED: ${e?.message}")
    if (!good) System.exit(1)
}
