package org.oneios.companion.ui

import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.text.format.Formatter
import java.io.File
import org.oneios.companion.Root
import org.oneios.companion.core.IpaListing
import org.oneios.companion.core.IpaQueue
import org.oneios.companion.core.QueuedIpa

/** IPAs wait on the Android side; the next switch hands them to iOS, where the installer picks them up. */
internal class AppsPage(private val a: MainActivity) : Page {
    override val title = "Apps"
    override val view = a.column()
    private val work = Work(a)
    private var asUser = true
    private var strip = false
    private var items: List<QueuedIpa>? = null
    private var busy: String? = null
    private var support: IpaQueue.Support? = IpaQueue.Support.YES

    override fun onShow() { render(); refresh() }

    private fun render() {
        view.removeAllViews()
        val blocked = when (support) {
            IpaQueue.Support.NO -> "This version of OneiOS can't install apps from here. Update OneiOS, then try again."
            IpaQueue.Support.NOT_SET_UP -> "Switch to iOS once first, then add apps here."
            else -> null
        }
        if (blocked != null) view.section("Add an app").row("Not available yet", blocked)
        else view.section("Add an app").apply {
            row("Choose an IPA file", busy ?: "It has to be decrypted. Apps straight from the App Store won't open.", chevron = busy == null) { if (busy == null) pick() }
            switchRow("Install as a user app", "You can delete it from the Home Screen, like any other app. Off installs it as a system app.", asUser) { asUser = it }
            switchRow("Remove encrypted extensions", "Turn on if an app won't install because of its widgets or extensions.", strip) { strip = it }
        }
        val list = view.section("Waiting for iOS")
        val now = items
        when {
            now == null -> list.row("Checking\u2026")
            now.isEmpty() -> list.row("No apps waiting", "Apps you add show up here until the next switch to iOS.")
            else -> now.forEach { q ->
                val about = listOfNotNull(Formatter.formatShortFileSize(a, q.sizeBytes), if (q.asUser) "User app" else "System app", if (q.stripEncryptedPlugins) "Extensions removed" else null)
                list.row(label(q), about.joinToString(" \u00B7 "), action = "Remove", onAction = { remove(q) })
            }
        }
    }

    private fun pick() {
        @Suppress("DEPRECATION")
        a.startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(DocumentsContract.EXTRA_INITIAL_URI, DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:Download"))
        }, MainActivity.REQ_PICK_IPA)
    }

    fun picked(uri: Uri) {
        val shown = a.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } ?: "app.ipa"
        if (!shown.endsWith(".ipa", ignoreCase = true)) return a.info("Not an IPA", "$shown is not an iOS app file.")
        val user = asUser
        val cut = strip
        busy = "Copying $shown\u2026"
        render()
        work.io({
            val cache = File(a.cacheDir, "pick-${System.nanoTime()}.ipa")
            try {
                (a.contentResolver.openInputStream(uri) ?: error("The file could not be opened.")).use { i -> cache.outputStream().use { o -> i.copyTo(o) } }
                val taken = IpaListing.parse(Root.exec.run(IpaQueue.listScript()) {}.output).map { it.name }.toSet()
                val safe = IpaQueue.safeName(shown)
                val name = IpaQueue.uniqueName(if (user) IpaQueue.asUserName(safe) else safe, taken)
                val r = Root.exec.run(IpaQueue.stageScript(cache.absolutePath, name, cut)) {}
                if (!r.ok) error(r.problem())
            } finally { cache.delete() }
        }) { r ->
            busy = null
            r.onFailure { a.info("Couldn't add the app", it.message ?: "Unknown error") }
            render()
            refresh()
        }
    }

    private fun label(q: QueuedIpa) = q.name.removeSuffix(IpaQueue.USER_SUFFIX).removeSuffix(".ipa")

    private fun remove(q: QueuedIpa) = a.confirm("Remove ${label(q)}?", "It won't be installed. Your original file stays where it is.", "Remove") {
        work.io({ Root.exec.run(IpaQueue.removeScript(q.name)) {} }) { refresh() }
    }

    private fun refresh() = work.io({
        IpaListing.parse(Root.exec.run(IpaQueue.listScript()) {}.output) to IpaQueue.parseSupport(Root.exec.run(IpaQueue.supportScript()) {}.output)
    }) { r ->
        items = r.getOrNull()?.first ?: emptyList()
        support = r.getOrNull()?.second
        render()
    }
}
