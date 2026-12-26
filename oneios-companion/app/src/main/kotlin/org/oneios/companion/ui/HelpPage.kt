package org.oneios.companion.ui

import android.app.Activity

/** How to get out of iOS, answers to what comes up most, and the logs. */
internal class HelpPage(private val a: Activity) : Page {
    override val title = "Help"
    override val view = a.column().apply {
        section("Stuck in iOS?").apply {
            row("Hold Volume Up + Volume Down", "Three seconds takes you back to One UI.")
            row("Hold Power + Volume Down", "Restarts the phone if the first one doesn't work.")
        }
        section("Common questions").apply {
            row("iOS stutters at first", "The first time you open each app, its graphics are prepared. It gets smoother after that.")
            row("An app won't install", "It may still be encrypted. Only decrypted IPA files work.")
            row("Where are my iOS apps and files?", "On this phone, apart from your One UI ones. They're still there the next time you switch.")
        }
        section("If something goes wrong").row("Logs", "The last switch, and what this app did", chevron = true) { a.startActivity(PageActivity.intent(a, PageActivity.Which.LOGS)) }
        note("OneiOS Companion ${a.packageManager.getPackageInfo(a.packageName, 0).versionName}")
    }
}
