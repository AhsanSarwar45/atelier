package app.atelier.android

import android.app.AlarmManager
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * Keeps a connection to the current server open and turns its notes into
 * notifications, whether or not the app is open. It is a foreground service,
 * so Android leaves it running and shows a permanent notification for it.
 */
class NotificationService : Service() {
    private lateinit var servers: SavedServers
    private lateinit var notifications: Notifications
    private lateinit var awake: PowerManager.WakeLock
    private var listener: Listener? = null

    private val networks = object : ConnectivityManager.NetworkCallback() {
        private var last: Network? = null

        // Android leaves a connection open that belongs to the earlier network.
        override fun onAvailable(network: Network) {
            if (last != null && last != network) listener?.reconnect()
            last = network
            listener?.hurry()
        }

        override fun onLost(network: Network) {
            listener?.reconnect()
        }
    }

    override fun onCreate() {
        super.onCreate()
        servers = SavedServers.of(this)
        notifications = Notifications(this)
        awake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "atelier:notifications")
        awake.setReferenceCounted(false)
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(networks)
        running = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val server = servers.current
        val asked = server?.let { Asked(it, servers.wants(it)) }
        val same = listener?.takeIf { it.asked == asked }
        val notification = notifications.connection(server, same?.connected == true)
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(Notifications.CONNECTION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
            } else {
                startForeground(Notifications.CONNECTION_ID, notification)
            }
        } catch (_: IllegalStateException) {
            // Android started the service again by itself, in the background,
            // while its use is restricted. Opening the app starts it.
            stopSelf()
            return START_NOT_STICKY
        }
        if (same != null) {
            same.hurry()
            return START_STICKY
        }
        listener?.stop()
        listener = asked?.let(::Listener)
        if (listener == null) stopSelf()
        return START_STICKY
    }

    override fun onDestroy() {
        running = null
        listener?.stop()
        getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(networks)
        if (awake.isHeld) awake.release()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private data class Asked(val server: String, val wants: Wants)

    /** One thread that stays connected to one server until it is stopped. */
    private inner class Listener(val asked: Asked) {
        private val wake = Semaphore(0)
        @Volatile private var stopped = false
        @Volatile private var open: HttpURLConnection? = null
        @Volatile var connected = false
            private set

        init {
            thread(name = "notifications", isDaemon = true) { keepListening() }
        }

        /** Tries now instead of at the end of the wait. */
        fun hurry() {
            if (!connected) wake.release()
        }

        fun reconnect() {
            val open = open ?: return
            // Closing waits for the network, which the main thread may not do.
            thread(isDaemon = true) { open.disconnect() }
        }

        fun stop() {
            stopped = true
            wake.release()
            reconnect()
        }

        private fun keepListening() {
            var failures = 0
            while (!stopped) {
                wake.drainPermits()
                val longest = failures >= WAITS_S.lastIndex
                // The phone stays awake for the short waits, which a restart
                // of the server ends, and not for the long ones.
                awake.acquire(if (longest) CONNECT_MS.toLong() else AWAKE_MS)
                try {
                    listen { failures = 0 }
                } catch (_: Exception) {
                    // The wait below is the answer to every failure. Closing a
                    // connection while it is read does not always end in an
                    // IOException, and anything uncaught here closes the app.
                }
                if (stopped) return
                says(false)
                if (longest) wakeLater()
                wake.tryAcquire(WAITS_S[failures.coerceAtMost(WAITS_S.lastIndex)], TimeUnit.SECONDS)
                failures++
            }
        }

        private fun listen(onConnected: () -> Unit) {
            val (server, wants) = asked
            var query = "needsAction=${wants.needsAction}&updates=${wants.updates}"
            servers.lastHeard(server)?.let { query += "&after=" + URLEncoder.encode(it, "UTF-8") }
            val connection = URL("$server/api/push/listen?$query").openConnection() as HttpURLConnection
            open = connection
            try {
                connection.connectTimeout = CONNECT_MS
                connection.readTimeout = SILENCE_MS
                connection.setRequestProperty("Accept", "text/event-stream")
                // Android asks for gzip by itself, which would hold notes back.
                connection.setRequestProperty("Accept-Encoding", "identity")
                // An older server answers with its page instead of the stream.
                if (connection.responseCode != 200 || connection.contentType?.startsWith("text/event-stream") != true) return
                val events = EventStream(
                    onReady = { at ->
                        onConnected()
                        if (at != null && servers.lastHeard(server) == null) servers.heard(server, at)
                        says(true)
                        if (awake.isHeld) awake.release()
                    },
                    onNote = { note ->
                        awake.acquire(NOTE_MS)
                        // A chat the user is looking at needs no notification.
                        if (MainActivity.pageOnScreen != ServerAddress.page(server, note.href)) notifications.show(server, note)
                        servers.heard(server, note.at)
                    },
                )
                connection.inputStream.bufferedReader().forEachLine { if (!stopped) events.line(it) }
            } finally {
                open = null
                connection.disconnect()
            }
        }

        private fun says(connected: Boolean) {
            if (this.connected == connected || stopped) return
            this.connected = connected
            notifications.showConnection(asked.server, connected)
        }
    }

    /** A sleeping phone stops counting time, so an alarm ends the longest waits. */
    private fun wakeLater() {
        val intent = PendingIntent.getBroadcast(this, 0, Intent(this, StartReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)
        getSystemService(AlarmManager::class.java)
            .setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + ALARM_MS, intent)
    }

    companion object {
        private var running: NotificationService? = null

        private val WAITS_S = longArrayOf(1, 2, 5, 10, 30, 60)
        private const val CONNECT_MS = 10_000
        /** More than two of the server's keep-alives (KEEP_ALIVE in routes/push.rs). */
        private const val SILENCE_MS = 150_000
        /** Long enough to reconnect after the server restarts for an update. */
        private const val AWAKE_MS = 60_000L
        private const val NOTE_MS = 5_000L
        private const val ALARM_MS = 15 * 60_000L

        /** Starts listening to the current server, or applies a change of it. */
        fun start(context: Context) {
            if (SavedServers.of(context).current == null) return stop(context)
            if (!context.getSystemService(NotificationManager::class.java).areNotificationsEnabled()) return
            try {
                context.startForegroundService(Intent(context, NotificationService::class.java))
            } catch (_: IllegalStateException) {
                // Android refuses this in the background while its use is
                // restricted. Opening the app starts it.
            }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, NotificationService::class.java))
        }

        /** Tries to connect now, and starts the service when it is not running. */
        fun hurry(context: Context) {
            val service = running ?: return start(context)
            service.listener?.hurry()
        }
    }
}

/** Runs after the phone restarts, after the app is updated and at the alarm that ends a long wait. */
class StartReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = NotificationService.hurry(context)
}
