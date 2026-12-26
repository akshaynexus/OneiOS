package org.oneios.companion.core

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.security.MessageDigest

private var failures = 0
private fun check(name: String, cond: Boolean) { if (!cond) { failures++; println("FAIL: $name") } else println("ok:   $name") }
private fun hex(b: ByteArray) = MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }

private fun tar(files: List<Pair<String, ByteArray>>, type: Char = '0'): ByteArray = ByteArrayOutputStream().apply {
    fun entry(name: String, data: ByteArray, t: Char) {
        val h = ByteArray(512)
        fun put(at: Int, s: String) = s.toByteArray().copyInto(h, at)
        put(0, name.take(100)); put(100, "0000644\u0000"); put(124, "%011o\u0000".format(data.size)); h[156] = t.code.toByte(); put(257, "ustar\u000000"); put(148, "        ")
        put(148, "%06o\u0000 ".format(h.sumOf { it.toInt() and 0xff }))
        write(h); write(data); write(ByteArray((512 - data.size % 512) % 512))
    }
    for ((n, d) in files) { if (n.length > 100) entry("././@LongLink", (n + "\u0000").toByteArray(), 'L'); entry(n, d, type) }
    write(ByteArray(1024))
}.toByteArray()

private val LONG = "lib/guest/" + "a".repeat(110) + ".bin"
private val FILES = listOf("bin/xnuhost" to ByteArray(700) { 7 }, "kernel/24C69/xnu.macho" to ByteArray(512) { 9 }, LONG to ByteArray(3))
private fun manifest(files: List<Pair<String, ByteArray>> = FILES, extra: String = "") = "{\"format\":1,\"name\":\"oneios-runtime\",\"version\":\"0.1.121\",\"session_abi\":1,\"xnuhost\":\"bin/xnuhost\",\"image_formats\":[1],$extra" +
    "\"kernel\":{\"build_id\":\"xnu-12377-1\",\"sha256\":\"${"c".repeat(64)}\",\"xnu\":\"xnu-12377/a+b\"},\"files\":[" +
    files.joinToString(",") { "{\"path\":\"${it.first}\",\"size\":${it.second.size},\"sha256\":\"${hex(it.second)}\",\"mode\":\"${if (it.first.startsWith("bin/")) "0755" else "0644"}\"}" } + "]}"

private const val BASE = "https://github.com/akshaynexus/OneiOS/releases/download/v0.1.121/"
private const val NAME = "oneios-runtime-0.1.121-arm64.tar.zst"
private val RELEASE = "{\"tag_name\":\"v0.1.121\",\"assets\":[{\"name\":\"$NAME\",\"size\":9,\"browser_download_url\":\"$BASE$NAME\"},{\"name\":\"$NAME.sha256\",\"size\":9,\"browser_download_url\":\"$BASE$NAME.sha256\"}]}"
private const val OK = "{\"ev\":\"ok\",\"id\":\"1\",\"cmd\":\"make-image\",\"files\":15,\"format\":1,\"version\":\"27.3\",\"build\":\"24C69\",\"text\":\"done\"}"

/** A phone that checks what arrives as root's script does. */
private class Phone(var runtime: Boolean, val pack: ByteArray = tar(listOf("runtime.json" to manifest().toByteArray()) + FILES), val events: List<String> = listOf(OK), val open: Boolean = false) : SetupIo {
    override var stopped = false
    val verbs = ArrayList<String>()
    var request = ""
    var cancelled = false
    var image = false
    override fun bundled() = BundledScript("/data/user/0/org.oneios.companion/cache/oneios_root.sh", "b".repeat(64))
    override fun text(url: String) = if (url == RuntimeRelease.LATEST) RELEASE else "${"d".repeat(64)}  $NAME\n"
    override fun runtimeTar(release: RuntimeRelease, sha256: String, progress: (Long) -> Unit): () -> InputStream { progress(4); return { pack.inputStream() } }
    override fun root(script: RootScript, feed: ((OutputStream) -> Unit)?): ExecResult {
        val w = Regex("oneios_root.sh (.*)\n").find(script.text)?.groupValues?.get(1).orEmpty().replace("'", "").split(' ')
        if (script.text.startsWith("umask")) verbs += w.joinToString(" ")
        when {
            script.text.contains("STAGE_CREATE") -> { verbs += "create"; return ExecResult(0, "") }
            script.text.contains("ROOTSCRIPT_CHECK") -> return ExecResult(0, "@@RESULT rootscript missing\n")
            script.text.contains("ROOTSCRIPT_INSTALL") -> { verbs += "script"; return ExecResult(0, "") }
            w[0] == "receive" -> {
                val b = ByteArrayOutputStream().also { feed!!(it) }.toByteArray()
                return if (b.size.toString() == w[3] && hex(b) == w[4]) ExecResult(0, "@@OK receive\n") else ExecResult(2, "@@REFUSED ${w[2]} did not arrive intact\n")
            }
            w[0] == "status" -> return ExecResult(0, "@@RESULT stage present\n" + (if (runtime) "@@RESULT rtkernel 24C69 kernel/24C69/xnu.macho xnu-1\n@@RESULT rtkb 24C69 ${"e".repeat(64)}\n" else "") + (if (open) "@@RESULT session open running\n" else "") + "@@OK status\n")
            w[0] == "finish" && w[1] == "runtime" -> runtime = true
            w[0] == "finish" && w[1] == "image" -> image = true
        }
        return ExecResult(0, "@@OK\n")
    }
    override fun tool(script: RootScript, request: String, cancel: String, onLine: (String) -> Boolean): ExecResult {
        verbs += "tool"; this.request = request
        for (e in events) { if (e == "STOP") { stopped = true; cancelled = true; continue }; if (onLine(e)) break }
        return ExecResult(0, "")
    }
}
private fun run(p: Phone, shows: MutableList<SetupProgress> = ArrayList()): Throwable? = runCatching { SetupFlow(p, IosChoice.IOS_27_3) { shows += it }.run() }.exceptionOrNull()

fun main() {
    // --- a phone with nothing on it
    var p = Phone(false)
    val shows = ArrayList<SetupProgress>()
    val e = run(p, shows)
    check("fresh: works${e?.let { " (${it.message})" } ?: ""}", e == null && p.runtime && p.image)
    check("fresh: folder and script come first", p.verbs.take(2) == listOf("create", "script"))
    check("fresh: every file arrives, the manifest first", p.verbs.filter { it.startsWith("receive") }.map { it.split(' ')[2] } == listOf("runtime.json", "bin/xnuhost", "kernel/24C69/xnu.macho", LONG))
    check("fresh: finish has root's ten words", "finish runtime 4 0.1.121 1 bin/xnuhost 1 0 xnu-12377-1 ${"c".repeat(64)} xnu-12377/a+b" in p.verbs)
    check("fresh: the image is finished with the tool's facts", p.verbs.last() == "finish image 15 1 27.3 24C69")
    check("fresh: the request names the version's own files", Json.obj(p.request)?.let { it["profile"] == "${Paths.STAGE}/runtime/lib/profiles/ios-27.3-iPhone18-2.toml" && it["xnu"] == "${Paths.STAGE}/runtime/kernel/24C69/xnu.macho" && it["kb"] == "${Paths.STAGE}/runtime/lib/kb/24C69" && it["resume"] == true } == true)
    check("fresh: the steps only go forward", shows.map { it.step }.zipWithNext().all { (a, b) -> a <= b })

    // --- the runtime is there already
    p = Phone(true)
    check("runtime there: kept, not replaced", run(p) == null && p.verbs.none { "runtime" in it })
    p = Phone(true, open = true)
    check("iOS runs: nothing starts", run(p) is IOException && p.verbs.none { it.startsWith("begin") })

    // --- packages that must not be used
    val bad = FILES.toMutableList().also { it[1] = it[1].first to ByteArray(512) { 1 } }
    p = Phone(false, pack = tar(listOf("runtime.json" to manifest().toByteArray()) + bad))
    check("damaged file: stops before finish", run(p)?.message.orEmpty().contains("intact") && p.verbs.none { it.startsWith("finish") })
    p = Phone(false, pack = tar(listOf("runtime.json" to manifest().toByteArray()) + FILES.dropLast(1)))
    check("missing file: stops before finish", run(p)?.message.orEmpty().contains("incomplete") && p.verbs.none { it.startsWith("finish") })
    p = Phone(false, pack = tar(listOf("runtime.json" to manifest().toByteArray()) + FILES + ("bin/more" to ByteArray(1))))
    check("unlisted file: refused", run(p) != null && p.verbs.none { it.startsWith("finish") })
    p = Phone(false, pack = tar(listOf("runtime.json" to manifest(FILES + ("../x" to ByteArray(1))).toByteArray())))
    check("path outside: refused before root", run(p) != null && p.verbs.none { it.startsWith("begin") })
    p = Phone(false, pack = tar(listOf("runtime.json" to manifest().toByteArray()), type = '2'))
    check("links: refused", run(p) != null && p.verbs.none { it.startsWith("begin") })
    p = Phone(false, pack = tar(listOf("runtime.json" to manifest(extra = "\"placeholder\":true,").toByteArray()) + FILES))
    check("stand-in runtime: refused", run(p) != null && p.verbs.none { it.startsWith("begin") })
    p = Phone(false, pack = tar(listOf("oneios-runtime/runtime.json" to manifest().toByteArray()) + FILES.map { "oneios-runtime/" + it.first to it.second }))
    check("packed in a folder: works", run(p) == null)

    // --- the tool
    p = Phone(true, events = listOf("{\"ev\":\"space\",\"id\":\"1\",\"need\":36000000000,\"free\":2700000000}", "{\"ev\":\"refused\",\"id\":\"1\",\"code\":\"space\",\"text\":\"x\"}"))
    check("no room: says how much", run(p)?.message == "Not enough free space: iOS needs 36.0 GB, this phone has 2.7 GB free." && !p.image)
    p = Phone(true, events = listOf("STOP", "{\"ev\":\"cancelled\",\"id\":\"1\",\"by\":\"request\"}"))
    check("stopped: no image, no error", run(p) is SetupStopped && !p.image)
    p = Phone(true, events = listOf("STOP", OK))
    check("stopped when whole: still finished", run(p) == null && p.image)
    p = Phone(true, events = emptyList())
    check("tool died: an error, no image", run(p) is IOException && !p.image)

    val t = ToolEvents()
    check("events: other lines are ignored", t.accept("su: hello") == null && t.accept("{\"ev\":\"ok\",\"id\":\"2\"}") == null && t.end == null)
    check("events: download", t.accept("{\"ev\":\"step\",\"id\":\"1\",\"step\":\"download\",\"text\":\"Getting iOS\"}") == SetupProgress(SetupStep.DOWNLOAD, "Getting iOS"))
    check("events: progress", t.accept("{\"ev\":\"progress\",\"id\":\"1\",\"step\":\"download\",\"done\":5,\"total\":20,\"eta\":90}") == SetupProgress(SetupStep.DOWNLOAD, "Getting iOS", 0.25, 90))
    check("events: heat", t.accept("{\"ev\":\"heat\",\"id\":\"1\",\"state\":\"paused\"}")?.line == "Cooling down. It goes on by itself.")
    check("events: build", t.accept("{\"ev\":\"step\",\"id\":\"1\",\"step\":\"decrypt\",\"text\":\"Decrypting\"}")?.step == SetupStep.BUILD)
    check("release: a file from elsewhere is refused", runCatching { RuntimeRelease.parse(RELEASE.replace("akshaynexus", "someone")) }.isFailure)
    check("release: a checksum for another file is refused", RuntimeRelease.sha256("${"d".repeat(64)}  other", NAME) == null)
    check("json: text round trip", Json.parse(Json.quote("a\"\\\n\u0001\u00e9")) == "a\"\\\n\u0001\u00e9")
    println(if (failures == 0) "ALL PASSED" else "$failures FAILED")
    if (failures != 0) System.exit(1)
}
