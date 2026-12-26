package org.oneios.companion.ui

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import org.oneios.companion.AppLog
import org.oneios.companion.Root
import org.oneios.companion.core.Preflight

/** The end of the switch log, and what root answered while this app ran. */
internal class LogsPage(private val a: Activity) : Page {
    override val title = "Logs"
    override val view = a.column()
    private val work = Work(a)
    private var shown = ""

    override fun onShow() { render("Last switch", "Reading\u2026"); switchLog() }

    private fun switchLog() = work.io({ Root.exec.run(Preflight.switchLogTail()) {} }) { r ->
        render("Last switch", r.getOrNull()?.output ?: r.exceptionOrNull()?.message.orEmpty())
    }

    private fun render(name: String, log: String) {
        shown = log
        view.removeAllViews()
        view.section("Show").apply {
            row("Last switch", "The end of the switch log") { switchLog() }
            row("This app", "What root answered since the app opened") { render("This app", AppLog.text()) }
            row("Copy", "Puts the log below on the clipboard") {
                (a.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("OneiOS Companion log", shown))
            }
        }
        view.section(name).addView(a.text(log.ifBlank { "Nothing here yet." }, 11f, mono = true).apply {
            setTextIsSelectable(true)
            setPadding(a.dp(18), a.dp(14), a.dp(18), a.dp(14))
        })
    }
}
