package app.prism.mobile.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import app.prism.mobile.core.Phase
import app.prism.mobile.prism
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * After the phone starts and after an update of the app, unfinished downloads go on. The system also
 * forgets its alarms then, and with another time or zone they would come at a wrong moment.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.prism
        when (intent.action) {
            // Both are moments when a hidden app may start a service. Making the process already
            // started the core; without the service the system would end it soon.
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> if (app.work.unfinished) app.work.start()
            Intent.ACTION_TIMEZONE_CHANGED, Intent.ACTION_TIME_CHANGED -> Unit
            else -> return
        }
        val waits = goAsync()
        app.scope.launch {
            try {
                withTimeoutOrNull(QueueClock.AWAKE) {
                    app.store.phase.first { it is Phase.Ready }
                    app.clock.look()
                }
            } finally {
                waits.finish()
            }
        }
    }
}
