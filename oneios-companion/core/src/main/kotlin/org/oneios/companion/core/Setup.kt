package org.oneios.companion.core

import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/** An iOS version the runtime can make on the phone from Apple's own files. The tool measures the exact room itself. */
enum class IosChoice(val version: String, val build: String, val downloadBytes: Long, val roomBytes: Long) {
    IOS_27_3("27.3", "24C69", 11_921_783_934L, 36L shl 30),
    IOS_27_2("27.2.1", "24B156", 11_718_249_424L, 36L shl 30);

    val profile get() = "runtime/lib/profiles/ios-$version-iPhone18-2.toml"
    val kernel get() = "runtime/kernel/$build/xnu.macho"
    val pairing get() = "runtime/lib/kb/$build"

    companion object {
        fun of(build: String?) = entries.firstOrNull { it.build == build } ?: entries.first()
        /** These phones use an iOS 16.5 image, which this app can't make yet. */
        fun supported(model: String) = listOf("SM-A356", "SM-A556", "SM-A566").none { model.uppercase().startsWith(it) }
    }
}

enum class SetupStep(val title: String) {
    CHECK("Check this phone"), RUNTIME("Get OneiOS"), DOWNLOAD("Download iOS from Apple"), BUILD("Build iOS on this phone"), FINISH("Finish setup")
}

/** What the setup screen shows. [fraction] is null while the length of the work is unknown. */
data class SetupProgress(val step: SetupStep, val line: String, val fraction: Double? = null, val secondsLeft: Long? = null)

class SetupStopped : IOException("Stopped")

/** Everything the setup needs from Android; the tests give it a fake phone. */
interface SetupIo {
    val stopped: Boolean
    /** Runs a script with [feed] as its stdin (null: empty). */
    fun root(script: RootScript, feed: ((OutputStream) -> Unit)? = null): ExecResult
    fun text(url: String): String
    /** Downloads [url] and returns a way to open the unpacked tar, once its size and SHA-256 are right. */
    fun runtimeTar(release: RuntimeRelease, sha256: String, progress: (Long) -> Unit): () -> InputStream
    /** Starts [script], writes [request] and hands every line to [onLine]; writes [cancel] once when stopped and closes the input once [onLine] says it is over. */
    fun tool(script: RootScript, request: String, cancel: String, onLine: (String) -> Boolean): ExecResult
    fun bundled(): BundledScript
}

/**
 * Sets OneiOS up with no PC: the runtime from GitHub, then `oneios-tool` on the phone fetches Apple's files and makes the
 * image. Root's script checks every file and puts a package in place only when it is whole. Stopping keeps what Apple's
 * servers already sent, so a later run goes on from there. The first switch prepares iKernel by itself.
 */
class SetupFlow(private val io: SetupIo, private val ios: IosChoice, private val show: (SetupProgress) -> Unit) {
    fun run() {
        show(SetupProgress(SetupStep.CHECK, "Asking for root access"))
        val b = io.bundled()
        must(io.root(StageScripts.create()))
        if (io.root(StageScripts.check()).results["rootscript"]?.endsWith(b.sha256) != true) must(io.root(StageScripts.install(b.path, b.sha256)))
        var st = status()
        if (st.sessionOpen) throw IOException("iOS is running. Go back to One UI first.")
        if (!canMake(st)) { runtime(); st = status() }
        if (!canMake(st)) throw IOException("The newest OneiOS runtime can't make iOS ${ios.version}. Pick another version.")
        image()
    }

    private class State(val sessionOpen: Boolean, val lines: List<String>)

    private fun status(): State {
        val r = io.root(SwitchCommand.status())
        if (r.output.lines().none { it.trim() == "@@OK status" }) throw IOException(r.problem())
        return State(RootStatus.parse(r.output).sessionOpen, r.output.lines().map { it.trim() })
    }

    private fun canMake(s: State) = s.lines.any { it.startsWith("@@RESULT rtkernel ${ios.build} ") } && s.lines.any { it.startsWith("@@RESULT rtkb ${ios.build} ") }

    private fun runtime() {
        show(SetupProgress(SetupStep.RUNTIME, "Looking for the newest version"))
        val rel = RuntimeRelease.parse(io.text(RuntimeRelease.LATEST))
        val sha = RuntimeRelease.sha256(io.text(rel.shaUrl), rel.name) ?: throw IOException("The runtime's checksum could not be read.")
        val open = io.runtimeTar(rel, sha) { show(SetupProgress(SetupStep.RUNTIME, "Downloading OneiOS ${rel.version}", it.toDouble() / rel.bytes)) }
        val (text, prefix) = open().use { s ->
            val tar = Tar(s)
            generateSequence { tar.next() }.firstOrNull { it.name.substringAfterLast('/') == RuntimeManifest.NAME && it.name.count { c -> c == '/' } <= 1 && it.size <= 4L shl 20 }
                ?.let { String(tar.data.readBytes()) to it.name.removeSuffix(RuntimeManifest.NAME) }
                ?: throw IOException("The OneiOS runtime has no ${RuntimeManifest.NAME}.")
        }
        val m = RuntimeManifest.parse(text)
        val wanted = m.files.associateBy { it.path }
        val total = m.files.sumOf { it.size }.coerceAtLeast(1)
        val bytes = text.toByteArray()
        must(io.root(verb("begin", "runtime")))
        receive(PackageFile(RuntimeManifest.NAME, bytes.size.toLong(), sha256(bytes), "0644")) { it.write(bytes) }
        var done = 0L
        var count = 0
        open().use { s ->
            val tar = Tar(s)
            while (true) {
                val e = tar.next() ?: break
                val path = e.name.removePrefix(prefix)
                if (path == RuntimeManifest.NAME) continue
                val f = wanted[path] ?: throw IOException("The OneiOS runtime holds a file it doesn't list.")
                if (f.size != e.size) throw IOException("The OneiOS runtime is damaged ($path).")
                show(SetupProgress(SetupStep.RUNTIME, "Installing OneiOS ${m.version}", done.toDouble() / total))
                receive(f) { tar.data.copyTo(it, 1 shl 16) }
                done += f.size
                count++
            }
        }
        if (count != m.files.size) throw IOException("The OneiOS runtime is incomplete.")
        must(io.root(verb("finish", *m.finishArgs().toTypedArray())))
    }

    private fun receive(f: PackageFile, feed: (OutputStream) -> Unit) =
        must(io.root(verb("receive", "runtime", f.path, f.size.toString(), f.sha256, f.mode), feed))

    private fun image() {
        must(io.root(verb("begin", "image")))
        show(SetupProgress(SetupStep.DOWNLOAD, "Starting"))
        val s = Paths.STAGE
        val keys = listOf(
            "profile" to "$s/${ios.profile}", "indir" to "$s/make/inputs", "out" to "$s/image.new", "sums_list" to "$s/image.new.sha256",
            "ids_list" to "$s/image.new.ids", "work" to "$s/make", "xnu" to "$s/${ios.kernel}", "kb" to "$s/${ios.pairing}",
        )
        val request = "{\"cmd\":\"make-image\",\"id\":\"1\",\"resume\":true" + keys.joinToString("") { ",\"${it.first}\":${Json.quote(it.second)}" } + "}"
        val t = ToolEvents()
        val r = io.tool(verb("tool", "work"), request, "{\"cmd\":\"cancel\",\"id\":\"1\"}") { l -> t.accept(l)?.let(show); t.end != null }
        val end = t.end
        // A stop that came when the image was already whole changes nothing: it is put in place.
        if (end == null || end["ev"] != "ok") {
            if (io.stopped || end?.get("ev") == "cancelled") throw SetupStopped()
            throw IOException(t.problem() ?: r.refused ?: "The setup tool ended early. Your downloads are kept.")
        }
        fun word(k: String) = end[k]?.toString()?.takeIf { Regex("[A-Za-z0-9][A-Za-z0-9._-]{0,39}").matches(it) } ?: throw IOException("The setup tool's answer has no $k.")
        show(SetupProgress(SetupStep.FINISH, "Putting iOS in place"))
        must(io.root(verb("finish", "image", word("files"), word("format"), word("version"), word("build"))), stoppable = false)
    }

    private fun must(r: ExecResult, stoppable: Boolean = true) {
        if (stoppable && io.stopped) throw SetupStopped()
        if (!r.ok) throw IOException(r.problem())
    }

    companion object {
        /** One call of root's script; every word is quoted. */
        fun verb(vararg words: String) = RootScript("umask 077\ncd ${Paths.STAGE} || exit 2\nexec sh ${Paths.ROOT_SCRIPT} ${words.joinToString(" ") { Shell.quote(it) }}\n")

        private fun sha256(b: ByteArray) = java.security.MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }
    }
}

/** `oneios-tool serve`'s JSON lines, read into what the screen shows. */
class ToolEvents {
    /** The request's last event (`ok`, `refused`, `failed` or `cancelled`); null until it came. */
    var end: Map<*, *>? = null
        private set
    private var space: Map<*, *>? = null
    private var step = SetupStep.DOWNLOAD
    private var line = "Starting"

    fun accept(text: String): SetupProgress? {
        if (!text.startsWith("{\"ev\":")) return null
        val e = Json.obj(text) ?: return null
        if (e["id"] != "1") return null
        return when (e["ev"]) {
            "step" -> {
                val id = e["step"].toString()
                step = if (id in FETCH) SetupStep.DOWNLOAD else SetupStep.BUILD
                line = e["text"]?.toString() ?: id
                SetupProgress(step, line)
            }
            "progress" -> {
                val total = (e["total"] as? Number)?.toDouble() ?: 0.0
                SetupProgress(step, line, if (total > 0) ((e["done"] as? Number)?.toDouble() ?: 0.0).div(total).coerceIn(0.0, 1.0) else null, (e["eta"] as? Number)?.toLong())
            }
            "net" -> SetupProgress(step, if (e["state"] == "waiting") "Waiting for the network" else line)
            "heat" -> SetupProgress(step, if (e["state"] == "paused") "Cooling down. It goes on by itself." else line)
            "space" -> { space = e; null }
            "ok", "refused", "failed", "cancelled" -> { end = e; null }
            else -> null
        }
    }

    fun problem(): String? {
        val e = end ?: return null
        val need = (space?.get("need") as? Number)?.toLong()
        val free = (space?.get("free") as? Number)?.toLong()
        if (e["code"] == "space" && need != null && free != null) return "Not enough free space: iOS needs ${gb(need)}, this phone has ${gb(free)} free."
        return e["text"]?.toString()
    }

    companion object {
        /** The steps that only wait for Apple's servers. */
        private val FETCH = setOf("check", "directory", "download")
        fun gb(bytes: Long): String = "%.1f GB".format(java.util.Locale.ROOT, bytes / 1e9)
    }
}
