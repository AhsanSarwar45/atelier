package app.atelier.android

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle

/**
 * Sift's icon among the phone's apps, which opens Sift in the app's one window.
 *
 * It is no `activity-alias` of [MainActivity]: Android would name the window
 * after the icon that opened it first, and close it when that icon is disabled.
 */
class SiftActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        startActivity(Intent(this, MainActivity::class.java).putExtra(MainActivity.SIDE, Side.SIFT.key).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        finish()
    }

    companion object {
        /** Shows the icon only while the current server has Sift enabled. */
        fun enable(context: Context, enabled: Boolean) {
            val icon = ComponentName(context, SiftActivity::class.java)
            val wanted = if (enabled) PackageManager.COMPONENT_ENABLED_STATE_ENABLED else PackageManager.COMPONENT_ENABLED_STATE_DEFAULT
            // The phone's launcher reads all icons of the app again after each call.
            if (context.packageManager.getComponentEnabledSetting(icon) == wanted) return
            context.packageManager.setComponentEnabledSetting(icon, wanted, PackageManager.DONT_KILL_APP)
        }
    }
}
