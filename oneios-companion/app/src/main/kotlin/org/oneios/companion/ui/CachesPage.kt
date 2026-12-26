package org.oneios.companion.ui

import android.app.Activity
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import org.oneios.companion.Root
import org.oneios.companion.core.CacheWarm
import org.oneios.companion.core.RootScript

/** The graphics caches of iOS: what is there, backups, and putting one back. Refused while iOS runs. */
internal class CachesPage(private val a: Activity) : Page {
    override val title = "Shader caches"
    override val view = a.column()
    private val work = Work(a)
    private var out: List<String>? = null
    private var busy = false

    override fun onShow() { render(); refresh() }

    private fun lines(tag: String) = out.orEmpty().filter { it.startsWith("$tag ") }.map { it.removePrefix("$tag ") }

    private fun render() {
        view.removeAllViews()
        view.section("On this phone").apply {
            val caches = lines("@@CACHE")
            if (out == null) row("Checking\u2026") else if (caches.isEmpty()) row("No caches yet", "iOS makes them the first time you use it.")
            caches.forEach { c ->
                val kb = c.substringAfterLast(' ').removeSuffix("KiB").toLongOrNull()
                row(c.substringBeforeLast(' ').substringAfterLast('/'), kb?.let { if (it >= 1024) "${it / 1024} MB" else "$it KB" })
            }
        }
        view.section("Backups").apply {
            row("Back up now", if (busy) "Working\u2026" else "Keeps a copy for this version of OneiOS", chevron = true) {
                if (!busy) a.input("Backup name", "Letters, digits, . _ -", "tour-" + SimpleDateFormat("MMdd-HHmm", Locale.US).format(Date())) { n ->
                    change("Backed up", "You can restore it here later.") { CacheWarm.backup(n.trim()) }
                }
            }
            val fits = lines("@@BACKUPFP").associate { it.substringBeforeLast(' ') to it.substringAfterLast(' ') }
            lines("@@BACKUP").forEach { n ->
                val aside = n.contains(".replaced-")
                val ok = !aside && fits[n] == "match"
                val about = if (ok) "Made for this version. Tap to restore." else if (aside) "Set aside when you restored a backup" else "Made for another version, so it can't be used"
                row(n, about, action = "Delete", onAction = {
                    if (!busy) a.confirm("Delete $n?", "This can't be undone. The caches iOS uses now stay.", "Delete") { change("Deleted", "The space is free again.") { CacheWarm.delete(n) } }
                }, onClick = if (!ok) null else ({
                    if (!busy) a.confirm("Restore $n?", "The caches in use now are set aside, not deleted.", "Restore") {
                        change("Restored", "iOS uses it the next time it starts.") { CacheWarm.restore(n) }
                    }
                }))
            }
        }
        view.section("Warm up iOS").apply { CacheWarm.tour.forEachIndexed { i, t -> row("Step ${i + 1}", t) } }
        view.note("Each screen is prepared the first time it's drawn, which can look like stutter. Going through these steps once gets most of that out of the way.")
    }

    private fun change(done: String, about: String, script: () -> RootScript) {
        val s = try { script() } catch (e: IllegalArgumentException) { return a.info("That won't work", e.message ?: "") }
        busy = true
        render()
        work.io({ Root.exec.run(s) {} }) { r ->
            busy = false
            val res = r.getOrNull()
            if (res?.ok == true) a.info(done, about) else a.info("That didn't work", res?.problem() ?: r.exceptionOrNull()?.message ?: "Unknown error")
            refresh()
        }
    }

    private fun refresh() = work.io({ Root.exec.run(CacheWarm.status()) {} }) { r -> out = r.getOrNull()?.output.orEmpty().lines(); render() }
}
