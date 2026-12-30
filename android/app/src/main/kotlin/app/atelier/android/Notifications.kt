package app.atelier.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri

/** What the app shows in Android's notification list. */
class Notifications(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    init {
        val channel = { id: String, name: Int, importance: Int -> NotificationChannel(id, context.getString(name), importance) }
        manager.createNotificationChannels(
            listOf(
                channel(NEEDS_ACTION, R.string.channel_needs_action, NotificationManager.IMPORTANCE_HIGH),
                channel(UPDATES, R.string.channel_updates, NotificationManager.IMPORTANCE_DEFAULT),
                channel(CONNECTION, R.string.channel_connection, NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
            ),
        )
    }

    fun show(server: String, note: Note) {
        val notification = Notification.Builder(context, if (note.needsAction) NEEDS_ACTION else UPDATES)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(context.getColor(R.color.accent))
            .setContentTitle(note.title)
            .setContentText(note.body)
            .setContentIntent(opens(ServerAddress.page(server, note.href)))
            .setAutoCancel(true)
            .build()
        manager.notify(server + note.tag, NOTE_ID, notification)
    }

    /** Removes the notification of a page the user has opened. */
    fun clear(server: String, page: String) = manager.cancel(server + page.removePrefix(server), NOTE_ID)

    /** The permanent notification that lets the app keep listening while it is closed. */
    fun connection(server: String?, connected: Boolean): Notification {
        val text = if (connected) R.string.connection_on else R.string.connection_off
        return Notification.Builder(context, CONNECTION)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(context.getColor(R.color.accent))
            .setContentTitle(context.getString(text, server?.let(ServerAddress::name) ?: context.getString(R.string.app_name)))
            .setContentIntent(opens(null))
            .setOngoing(true)
            .setShowWhen(false)
            .build()
    }

    fun showConnection(server: String, connected: Boolean) = manager.notify(CONNECTION_ID, connection(server, connected))

    private fun opens(page: String?): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).setAction(Intent.ACTION_VIEW)
        // The page is part of what makes two of these different to Android.
        page?.let { intent.data = Uri.parse(it) }
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    companion object {
        const val CONNECTION_ID = 1
        private const val NOTE_ID = 2
        private const val NEEDS_ACTION = "needs-action"
        private const val UPDATES = "updates"
        private const val CONNECTION = "connection"
    }
}
