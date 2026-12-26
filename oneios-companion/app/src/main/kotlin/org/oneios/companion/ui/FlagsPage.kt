package org.oneios.companion.ui

import android.app.Activity
import android.os.Build
import org.oneios.companion.Root
import org.oneios.companion.core.ConfCommands
import org.oneios.companion.core.DeviceProfiles
import org.oneios.companion.core.FlagCatalog
import org.oneios.companion.core.FlagRows
import org.oneios.companion.core.FlagSet

/** The runtime's settings file, edited as a pending set and applied as one change. Root refuses it while iOS runs. */
internal class FlagsPage(private val a: Activity) : Page {
    override val title = "Runtime settings"
    override val view = a.column()
    private val work = Work(a)
    private val profile = DeviceProfiles.forModel(Build.MODEL)
    private var current = FlagSet.empty()
    private var wanted = FlagSet.empty()

    override fun onShow() = reload()

    private fun reload() = work.io({ Root.exec.run(ConfCommands.readFile()) {} }) { r ->
        val res = r.getOrNull()
        (res?.error ?: r.exceptionOrNull()?.message)?.let { a.info("Couldn't read the settings", it) }
        current = FlagSet.parse(res?.output.orEmpty())
        wanted = current
        render()
    }

    private fun set(name: String, value: String) {
        try { wanted = wanted.with(name, value); render() } catch (e: IllegalArgumentException) { a.info("That won't work", e.message ?: "") }
    }

    private fun render() {
        view.removeAllViews()
        val diff = current.diff(wanted)
        view.section(null).apply {
            if (diff.isEmpty()) row("No changes yet", "Tap a setting to change it. Nothing is saved until you apply it.")
            else {
                row(if (diff.size == 1) "Apply 1 change" else "Apply ${diff.size} changes", diff.joinToString("\n"), chevron = true) { apply(diff) }
                row("Discard changes") { wanted = current; render() }
            }
            if (profile.recommended.any { (k, v) -> wanted[k] != v }) row("Use the ${profile.title} settings", "Fills in the values known to work on this phone") {
                profile.recommended.forEach { (k, v) -> wanted = wanted.with(k, v) }
                render()
            }
            row("Add a setting", "For settings that aren't listed here") {
                a.input("Add a setting", "name=value", "") { t ->
                    val i = t.indexOf('=')
                    if (i <= 0) a.info("That won't work", "Write it as name=value.") else set(t.substring(0, i).trim(), t.substring(i + 1))
                }
            }
        }
        for ((group, rows) in FlagRows.build(wanted, profile).groupBy { it.group }) {
            val card = view.section(group)
            for (f in rows) {
                val more = listOfNotNull(
                    f.value ?: "Not set", f.help,
                    if (f.differsFromProfile) "Known to work here: ${f.profileValue}" else null,
                    if (current[f.name] != f.value) "Changed, not applied yet" else null,
                )
                card.row(f.name, more.joinToString("\n"), action = if (f.value != null) "Remove" else null, onAction = { wanted = wanted.without(f.name); render() }) {
                    a.input(f.name, "value", f.value ?: "") { set(f.name, it) }
                }
            }
        }
        view.note("Set for this phone by the runtime itself: " + FlagCatalog.hostRowEnv.entries.joinToString { "${it.key}=${it.value}" })
    }

    private fun apply(diff: List<String>) = a.confirm("Apply these changes?", diff.joinToString("\n") + "\n\nThey take effect the next time iOS starts.", "Apply") {
        val scripts = ConfCommands.apply(current, wanted)
        work.io({ scripts.asSequence().map { Root.exec.run(it) {} }.firstOrNull { !it.ok }?.problem() }) { r ->
            (r.getOrNull() ?: r.exceptionOrNull()?.message)?.let { a.info("Couldn't apply them", it) }
            reload()
        }
    }
}
