package org.oneios.companion.core

import java.io.EOFException
import java.io.IOException
import java.io.InputStream

/** The newest OneiOS runtime on GitHub: one `.tar.zst` and the file with its SHA-256. */
data class RuntimeRelease(val version: String, val name: String, val url: String, val bytes: Long, val shaUrl: String) {
    companion object {
        const val REPO = "akshaynexus/OneiOS"
        const val LATEST = "https://api.github.com/repos/$REPO/releases/latest"
        private const val FILES = "https://github.com/$REPO/releases/download/"
        private const val MAX_BYTES = 512L shl 20
        private val ASSET = Regex("oneios-runtime-([0-9A-Za-z][0-9A-Za-z._-]{0,39})-arm64\\.tar\\.zst")

        fun parse(json: String): RuntimeRelease {
            val assets = ((Json.parse(json) as? Map<*, *>)?.get("assets") as? List<*>).orEmpty().filterIsInstance<Map<*, *>>()
            fun url(a: Map<*, *>) = (a["browser_download_url"] as? String)?.takeIf { it.startsWith(FILES) }
            val a = assets.singleOrNull { ASSET.matches(it["name"] as? String ?: "") } ?: throw IOException("The newest OneiOS release has no runtime package.")
            val name = a["name"] as String
            val bytes = (a["size"] as? Long)?.takeIf { it in 1..MAX_BYTES } ?: throw IOException("The runtime package has no usable size.")
            val sha = assets.firstOrNull { it["name"] == "$name.sha256" }?.let(::url) ?: throw IOException("The runtime package has no checksum.")
            return RuntimeRelease(ASSET.matchEntire(name)!!.groupValues[1], name, url(a) ?: throw IOException("The runtime package has an unexpected address."), bytes, sha)
        }

        /** The hash in a `sha256sum` line for [name], or null when the line is for another file. */
        fun sha256(text: String, name: String): String? {
            val w = text.lines().single { it.isNotBlank() }.trim().split(Regex("\\s+"))
            return w[0].lowercase().takeIf { HEX64.matches(it) && (w.size == 1 || w[1].removePrefix("*").substringAfterLast('/') == name) }
        }
    }
}

internal val HEX64 = Regex("[0-9a-f]{64}")

data class PackageFile(val path: String, val size: Long, val sha256: String, val mode: String)

/** `runtime.json`, checked: every value here becomes a word of a root command. */
class RuntimeManifest(val version: String, val files: List<PackageFile>, private val facts: List<String>) {
    /** Root's `finish runtime` arguments; the manifest itself counts as a file. */
    fun finishArgs(): List<String> = listOf("runtime", (files.size + 1).toString(), version) + facts

    companion object {
        const val NAME = "runtime.json"
        private val SEGMENT = Regex("[A-Za-z0-9_][A-Za-z0-9._+-]*")
        private val WORD = Regex("[A-Za-z0-9][A-Za-z0-9._-]{0,63}")
        private val FACT = Regex("[A-Za-z0-9._/+-]{1,120}")

        fun validPath(p: String) = p.length in 1..200 && ".." !in p && p.split('/').all(SEGMENT::matches)

        fun parse(text: String): RuntimeManifest {
            val root = Json.parse(text) as? Map<*, *> ?: bad("not an object")
            fun word(m: Map<*, *>, key: String) = (m[key] as? String)?.takeIf(WORD::matches) ?: bad("no usable $key")
            fun fact(m: Map<*, *>, key: String) = (m[key] as? String)?.takeIf(FACT::matches) ?: bad("no usable $key")
            if (root["format"] != 1L) bad("format ${root["format"]} is newer than this app")
            if (root["placeholder"] == true) bad("it is a stand-in that cannot start iOS")
            val files = (root["files"] as? List<*>).orEmpty().map { f ->
                val m = f as? Map<*, *> ?: bad("a file entry is damaged")
                val path = (m["path"] as? String)?.takeIf(::validPath) ?: bad("a file has an unsafe path")
                PackageFile(
                    path, (m["size"] as? Long)?.takeIf { it in 0..MAX_FILE } ?: bad("$path has no usable size"),
                    (m["sha256"] as? String)?.lowercase()?.takeIf(HEX64::matches) ?: bad("$path has no checksum"),
                    (m["mode"] ?: "0644").takeIf { it == "0644" || it == "0755" } as? String ?: bad("$path has an unexpected mode"),
                )
            }
            if (files.isEmpty() || files.size > 4096 || files.map { it.path }.toSet().size != files.size || files.any { it.path == NAME }) bad("its file list is damaged")
            val xnuhost = root["xnuhost"] as? String
            if (files.none { it.path == xnuhost && it.mode == "0755" }) bad("it has no program that starts iOS")
            val formats = (root["image_formats"] as? List<*>).orEmpty().map { it as? Long ?: bad("no usable image_formats") }.ifEmpty { bad("no image_formats") }
            val kernel = root["kernel"] as? Map<*, *>
            val k = if (kernel == null) listOf("none", "none", "none") else listOf(
                fact(kernel, "build_id"), (kernel["sha256"] as? String)?.takeIf(HEX64::matches) ?: bad("its kernel has no checksum"), fact(kernel, "xnu"),
            )
            return RuntimeManifest(word(root, "version"), files, listOf((root["session_abi"] as? Long ?: bad("no session_abi")).toString(), xnuhost!!, formats.distinct().joinToString(","), "0") + k)
        }

        private const val MAX_FILE = 4L shl 30
        private fun bad(why: String): Nothing = throw IOException("The OneiOS runtime can't be used: $why.")
    }
}

/** Reads a tar's plain files in order (ustar, GNU long names, pax paths). Links and devices are refused. */
class Tar(private val input: InputStream) {
    class Entry(val name: String, val size: Long)

    private var left = 0L
    private var pad = 0L

    /** The open entry's bytes. */
    val data: InputStream = object : InputStream() {
        override fun read(): Int { val b = ByteArray(1); return if (read(b, 0, 1) < 0) -1 else b[0].toInt() and 0xff }
        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (left == 0L) return -1
            val n = input.read(b, off, minOf(len.toLong(), left).toInt())
            if (n < 0) throw EOFException("the package ends too early")
            left -= n
            return n
        }
    }

    fun next(): Entry? {
        var longName: String? = null
        while (true) {
            skip(left + pad); left = 0; pad = 0
            val h = ByteArray(512)
            if (!fill(h) || h.all { it.toInt() == 0 }) return null
            val sum = h.indices.sumOf { if (it in 148..155) 32 else h[it].toInt() and 0xff }
            if (octal(h, 148, 8) != sum.toLong()) throw IOException("the package is damaged")
            left = octal(h, 124, 12)
            pad = (512 - left % 512) % 512
            when (val type = h[156].toInt().toChar()) {
                'L' -> longName = text(small())
                'x' -> longName = pax(small()) ?: longName
                'g', '5' -> Unit
                '0', '\u0000' -> {
                    val prefix = if (text(h.copyOfRange(257, 262)) == "ustar") text(h.copyOfRange(345, 500)) else ""
                    val short = text(h.copyOfRange(0, 100))
                    return Entry((longName ?: if (prefix.isEmpty()) short else "$prefix/$short").removePrefix("./"), left)
                }
                else -> throw IOException("the package holds an unexpected entry ($type)")
            }
        }
    }

    private fun small(): ByteArray {
        if (left > 65_536) throw IOException("the package is damaged")
        return data.readBytes()
    }

    private fun pax(b: ByteArray): String? {
        var i = 0
        while (i < b.size) {
            val sp = (i until b.size).firstOrNull { b[it] == ' '.code.toByte() } ?: break
            val len = String(b, i, sp - i).toIntOrNull() ?: break
            if (len <= sp - i + 1 || i + len > b.size) break
            val kv = String(b, sp + 1, i + len - sp - 2)
            if (kv.startsWith("path=")) return kv.substring(5)
            i += len
        }
        return null
    }

    private fun text(b: ByteArray) = String(b, 0, b.indexOf(0).let { if (it < 0) b.size else it })
    private fun octal(h: ByteArray, at: Int, n: Int) = text(h.copyOfRange(at, at + n)).trim().ifEmpty { "0" }.toLongOrNull(8) ?: throw IOException("the package is damaged")

    private fun fill(b: ByteArray): Boolean {
        var n = 0
        while (n < b.size) { val r = input.read(b, n, b.size - n); if (r < 0) { if (n == 0) return false else throw EOFException("the package ends too early") }; n += r }
        return true
    }

    private fun skip(n: Long) {
        var togo = n
        val b = ByteArray(65_536)
        while (togo > 0) { val r = input.read(b, 0, minOf(togo, b.size.toLong()).toInt()); if (r < 0) throw EOFException("the package ends too early"); togo -= r }
    }
}
