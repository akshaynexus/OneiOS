package org.oneios.companion.ui

import android.app.Activity
import java.io.File
import org.oneios.companion.Root
import org.oneios.companion.core.ConfCommands
import org.oneios.companion.core.Engine
import org.oneios.companion.core.FlagSet
import org.oneios.companion.core.Jailbreak
import org.oneios.companion.core.StageScripts

/** The choices most people make; everything else is one page deeper. */
internal class OptionsPage(private val a: Activity) : Page {
    override val title = "Options"
    override val view = a.column()
    private val work = Work(a)
    private var flags: FlagSet? = null
    private var jailbreak: Jailbreak.Installed? = null

    override fun onShow() { render(); reload() }

    private fun reload() = work.io({
        Root.exec.run(ConfCommands.readFile()) {}.takeIf { it.ok }?.let { FlagSet.parse(it.output) } to Jailbreak.parseStatus(Root.exec.run(Jailbreak.statusScript()) {}.output)
    }) { r ->
        r.onSuccess { (f, j) -> flags = f; jailbreak = j }
        render()
    }

    private fun render() {
        view.removeAllViews()
        view.section("How iOS runs").apply {
            row("Engine", a.chosenEngine().title, chevron = true) {
                val all = Engine.entries
                a.choose("Engine", all.map { it.title }, all.indexOf(a.chosenEngine())) { a.chooseEngine(all[it]); render() }
            }
            val f = flags
            val j = jailbreak
            val on = f != null && Jailbreak.isOn(f)
            val about = when {
                j == null -> "Checking\u2026"
                f == null -> "OneiOS isn't set up on this phone yet."
                !j.present -> "Not installed on this phone. Install it from your PC first."
                j.safeMode -> "Installed. Safe Mode is on because iOS crashed with a tweak."
                else -> "Sileo and /var/jb. Changes apply the next time iOS starts."
            }
            switchRow("Jailbreak", about, on, enabled = f != null && j != null && (j.present || on)) { set(it) }
        }
        view.section("Advanced").apply {
            row("Runtime settings", "Display, graphics, processor and startup settings", chevron = true) { a.startActivity(PageActivity.intent(a, PageActivity.Which.SETTINGS)) }
            row("Shader caches", "Back up and restore what makes apps open smoothly", chevron = true) { a.startActivity(PageActivity.intent(a, PageActivity.Which.CACHES)) }
            if (a.hasBundledRootScript()) row("Reinstall the start script", "Only if switching stopped working") { reinstall() }
        }
    }

    private fun set(on: Boolean) {
        val now = flags ?: return
        work.io({ ConfCommands.apply(now, Jailbreak.set(now, on)).map { Root.exec.run(it) {} }.firstOrNull { !it.ok }?.problem() }) { r ->
            (r.getOrNull() ?: r.exceptionOrNull()?.message)?.let { a.info("Couldn't change it", it) }
            reload()
        }
    }

    private fun reinstall() = a.confirm("Reinstall the start script?", "This replaces the script on the phone with the copy inside this app.", "Reinstall") {
        work.io({
            val b = a.bundledRootScript() ?: error("This build has no script inside.")
            try { Root.exec.run(StageScripts.install(b.path, b.sha256)) {} } finally { File(b.path).delete() }
        }) { r ->
            val res = r.getOrNull()
            if (res?.ok == true) a.info("Done", "The start script is in place.")
            else a.info("Couldn't reinstall it", res?.problem() ?: r.exceptionOrNull()?.message ?: "Unknown error")
        }
    }
}
