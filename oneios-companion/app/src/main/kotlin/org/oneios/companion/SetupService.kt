package org.oneios.companion

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import com.github.luben.zstd.ZstdInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import org.oneios.companion.core.BundledScript
import org.oneios.companion.core.ExecResult
import org.oneios.companion.core.IosChoice
import org.oneios.companion.core.RootScript
import org.oneios.companion.core.RuntimeRelease
import org.oneios.companion.core.SetupFlow
import org.oneios.companion.core.SetupIo
import org.oneios.companion.core.SetupProgress
import org.oneios.companion.core.SetupStopped
import org.oneios.companion.ui.PageActivity
import org.oneios.companion.ui.bundledRootScript

/** The one setup that may run. Screens watch it; it goes on without them. */
internal object SetupJob {
    sealed interface State {
        data object Idle : State
        data class Running(val progress: SetupProgress?, val stopping: Boolean = false) : State
        data class Failed(val why: String) : State
        data object Stopped : State
        data object Done : State
    }

    private val main = Handler(Looper.getMainLooper())
    private var io: PhoneSetupIo? = null
    var watcher: ((State) -> Unit)? = null
    var state: State = State.Idle
        private set

    /** Main thread only, like [state]. */
    private fun set(s: State) { state = s; watcher?.invoke(s) }

    fun start(c: Context, ios: IosChoice) {
        if (state is State.Running) return
        set(State.Running(null))
        c.startForegroundService(Intent(c, SetupService::class.java).putExtra(SetupService.BUILD, ios.build))
    }

    fun stop() {
        val s = state as? State.Running ?: return
        set(s.copy(stopping = true))
        io?.stop()
    }

    fun run(service: SetupService, ios: IosChoice) {
        val phone = PhoneSetupIo(service.applicationContext).also { io = it }
        Thread({
            var last = 0L
            val end = try {
                SetupFlow(phone, ios) { p ->
                    main.post { (state as? State.Running)?.let { set(it.copy(progress = p)) } }
                    val now = System.currentTimeMillis()
                    if (now - last > 1000) { last = now; service.notify(p) }
                }.run()
                State.Done
            } catch (_: SetupStopped) { State.Stopped } catch (e: Exception) {
                if (phone.stopped) State.Stopped else State.Failed(e.message ?: "Something went wrong.")
            } finally { phone.clean() }
            AppLog.add("# setup: $end")
            main.post { io = null; set(end); service.stopSelf() }
        }, "setup").start()
    }
}

/** Keeps the setup alive while the screen is off or another app is open. */
class SetupService : Service() {
    private var lock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel(CHANNEL, "Setup", NotificationManager.IMPORTANCE_LOW))
        startForeground(1, notification("Starting", null), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        if (lock == null) {
            lock = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "oneios:setup").apply { acquire(24 * 3600_000L) }
            SetupJob.run(this, IosChoice.of(intent?.getStringExtra(BUILD)))
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() { lock?.takeIf { it.isHeld }?.release(); super.onDestroy() }

    internal fun notify(p: SetupProgress) = getSystemService(NotificationManager::class.java).notify(1, notification("${p.step.title}: ${p.line}", p.fraction))

    private fun notification(text: String, fraction: Double?): Notification = Notification.Builder(this, CHANNEL)
        .setSmallIcon(R.drawable.tab_start)
        .setContentTitle("Setting up iOS").setContentText(text)
        .setProgress(1000, ((fraction ?: 0.0) * 1000).toInt(), fraction == null)
        .setOngoing(true).setOnlyAlertOnce(true)
        .setContentIntent(PendingIntent.getActivity(this, 0, PageActivity.intent(this, PageActivity.Which.SETUP), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        .build()

    internal companion object {
        const val BUILD = "build"
        private const val CHANNEL = "setup"
    }
}

/** The setup's hands on the real phone: GitHub, this app's cache folder, and root. */
internal class PhoneSetupIo(private val c: Context) : SetupIo {
    @Volatile override var stopped = false
        private set
    private var cancelTool: (() -> Unit)? = null
    private val script: BundledScript by lazy { c.bundledRootScript() ?: throw IOException("This build has no start script inside, so it can't set iOS up.") }
    private val pack = File(c.cacheDir, "runtime.tar.zst")

    fun stop() {
        stopped = true
        synchronized(this) { cancelTool }?.let { Thread(it).start() }
    }

    fun clean() { pack.delete(); File(c.cacheDir, "oneios_root.sh").delete() }

    override fun bundled() = script

    override fun root(script: RootScript, feed: ((OutputStream) -> Unit)?): ExecResult {
        if (feed == null) return Root.exec.run(script) {}
        return SuExec().stream(script, { p -> p.outputStream.use(feed) }) { _, l -> AppLog.add(l) }
    }

    override fun tool(script: RootScript, request: String, cancel: String, onLine: (String) -> Boolean): ExecResult {
        val r = SuExec(timeoutMs = 24 * 3600_000L).stream(script, { p ->
            val out = p.outputStream
            fun send(s: String) = synchronized(out) { runCatching { out.write((s + "\n").toByteArray()); out.flush() } }
            send(request)
            synchronized(this) { cancelTool = { send(cancel) } }
            if (stopped) send(cancel)
        }) { p, l ->
            if (!l.startsWith("{\"ev\":\"progress\"")) AppLog.add(l)
            // The tool ends when its input closes; it is closed once the request is over.
            if (onLine(l)) runCatching { p.outputStream.close() }
        }
        synchronized(this) { cancelTool = null }
        return r
    }

    private fun open(url: String): HttpURLConnection {
        val h = URL(url).openConnection() as HttpURLConnection
        h.connectTimeout = 20_000
        h.readTimeout = 30_000
        h.setRequestProperty("User-Agent", "OneiOS")
        try {
            if (h.responseCode == 200) return h
        } catch (e: IOException) { throw IOException("GitHub can't be reached. Check the internet connection.", e) }
        val code = h.responseCode
        h.disconnect()
        throw IOException(if (code == 403 || code == 429) "GitHub is busy. Try again in an hour." else "GitHub answered with error $code.")
    }

    override fun text(url: String): String = open(url).run { try { inputStream.use { String(it.readNBytes(4 shl 20)) } } finally { disconnect() } }

    override fun runtimeTar(release: RuntimeRelease, sha256: String, progress: (Long) -> Unit): () -> InputStream {
        val md = MessageDigest.getInstance("SHA-256")
        var done = 0L
        val h = open(release.url)
        try {
            h.inputStream.use { i ->
                pack.outputStream().use { o ->
                    val b = ByteArray(1 shl 16)
                    while (true) {
                        if (stopped) throw SetupStopped()
                        val n = i.read(b)
                        if (n < 0) break
                        done += n
                        if (done > release.bytes) throw IOException("The OneiOS download is larger than GitHub says.")
                        md.update(b, 0, n)
                        o.write(b, 0, n)
                        progress(done)
                    }
                }
            }
        } finally { h.disconnect() }
        if (done != release.bytes || md.digest().joinToString("") { "%02x".format(it) } != sha256) throw IOException("The OneiOS download is damaged. Try again.")
        return { ZstdInputStream(pack.inputStream().buffered(1 shl 16)).buffered(1 shl 16) }
    }
}
